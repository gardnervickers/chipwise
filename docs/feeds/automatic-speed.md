# Automatic RPM for drills and facing

`mymill_feeds.cutting_speed.resolve_automatic_surface_speed` resolves cutting-speed
bounds from tool, material, strategy and machine profiles. The optimizer chooses
RPM within those bounds. No starting RPM or mandatory manufacturer range is
required. An optional user cutting-speed range and independent RPM cap remain
available.

Supported families: drill, spot_drill and face_mill; the facing strategy also
accepts flat_endmill, single_flute_endmill and bullnose_endmill. Priority is
explicit surface-speed range, tool/material override, then generic family data.
Feed data is independent of this resolver: drill feed per revolution comes from
the operation or the drill feed table (see [hole making](holemaking.md)), and
face feed per tooth from the operation. This speed resolver never applies
diameter-scaled milling chipload to an insert face mill or drill.

## Generic data and assumptions

Generic drill speeds come from separate HSS/carbide technical tables in
`data/generic_drilling_speeds.yaml`, not inherited milling tables. The HSS source
is [RedLine's HSS drill table](https://www.redlinetools.com/customer/docs/skudocs/Drill-Cobalt-HSS-Speeds-Feeds-p340.pdf).
The carbide source is RedLine's general-purpose carbide drill table, printed page 263 of the
[drills technical information](https://www.redlinetools.com/customer/docs/RedLineToolsDrillsTechInfo.pdf)
(the drills.pdf link cited before has part numbers only, no speeds). Rows from another table
name it under `row_references`, and `row_notes` are shown with results that use the row.
SFM is converted using 0.3048 m/min per SFM.
Where HSS guidance supplies a single starting speed, the engine uses 50%-100%
of that point as an engineering search policy. This downward interval is our
policy, not a manufacturer-published range.

Starting ranges in m/min before machine and strategy scaling:

| Material | HSS drill | Carbide drill |
|---|---:|---:|
| Aluminum | 45.72–91.44 | 45.72–121.92 |
| High-silicon cast aluminum | none | 30.48–81.28 |
| A36 hot rolled | 14.478–28.956 | 25.908–45.72 |
| 1018 | 14.478–28.956 | 25.908–45.72 |
| 4140 | 13.716–24.384 | 19.812–36.576 |
| Titanium | 4.572–13.716 | 13.716–60.96 |
| Brass | 27.432–35.052 | 30.48–91.44 |
| Cast iron | 24.384–30.48 | 30.48–91.44 |
| Austenitic stainless | 3.9624–7.9248 | 9.144–27.432 |
| Acetal | 30.48–38.1 | 76.2–182.88 |
| Machinable wax | 30.48–38.1 | 76.2–182.88 |

1018 shares RedLine's low-carbon rows with A36. 4140 HSS uses the technical
information's HSS table (45-80 SFM), because the HSS chart prints medium-carbon
steel faster than low-carbon steel; its carbide row is the medium alloy steel row.
Titanium HSS uses the same HSS table (15-45 SFM, where the chart's 20-75 SFM also
covers commercially pure grades), and its carbide row is p263's 45-200 SFM. High-
silicon cast aluminum is carbide only, because its material profile rules out
HSS: RedLine's high-performance tables run it at two thirds of the low-silicon
speed, and that ratio applied to p263's aluminum row gives 100-267 SFM.

Every built-in material has a row for each drill material its profile cuts, and a
test keeps it so. A material without a row (a profile you add) uses its milling
speed range with a warning, in the palette as in `calculate`; one with no data for
the drill's material at all (an HSS drill in high-silicon aluminum) asks for a
drill of a material it has data for.

When a drill is too large to turn as slowly as its table speed needs, the
calculation fails with the RPM the drill needs, the spindle's minimum, and how
much faster that is (a 10 mm HSS drill in stainless on mymill: at most 227 rpm
against 300, 32% faster), and suggests a carbide drill, milling the hole, or a
cutting speed entered by hand to run at the minimum anyway. The generic speed is
never raised to meet the minimum on its own.

Spot drills share the generic drilling baseline, with a warning: engaged tip
diameter is not modeled. Acetal maps to the broad plastics group; wax uses that
as a proxy. Carbide cast iron maps to the malleable-cast group as a generic proxy.
Actual alloy/hardness, coatings, coolant and hole-depth effects remain unresolved.
Manufacturer/tool-specific data and optional overrides take precedence.

Generic facing uses the selected material profile's milling speed ranges for
HSS or carbide. These are existing generic profiles, not new insert-specific
recommendations. Insert grade/contact geometry is not modeled. This automatic
speed fallback does not change the separate face-feed rule requiring explicit
feed/tooth or tool-specific feed data.

## Machine limits and overrides

Generic data applies `machine.surface_speed_scale` to its upper endpoint, without
pushing that endpoint below the starting minimum, then applies strategy speed
scaling. Explicit ranges bypass both scales; stored tool overrides receive only
strategy scaling, preserving existing behavior.

All sources intersect machine min/max RPM and optional RPM cap. If the reachable
maximum is below a generic starting minimum, the resolver permits a fixed speed
at that reachable maximum and reports the reduction. It never raises a generic
speed above its maximum to satisfy a machine minimum RPM. Explicit and stored
tool-specific ranges require actual overlap; they are not reduced beyond their
bounds. Incompatible minimum RPM or cap remains an actionable error.

For the fixture machine (4250 maximum RPM, surface-speed scale 0.9), an aluminum
HSS 4 mm spot drill can reach 4250 RPM and a 6.5 mm drill reaches approximately
4030 RPM under the generic speed envelope. These are software checks at specified
inputs, not physical validation. Actual feed and RPM remain subject to load,
feed, power and torque constraints.

## Adapter contract

Inputs: machine, tool, material, strategy; optional `surface_speed: Range` in
m/min; optional `rpm_cap` in revolutions/minute. Return object exposes `as_dict()`:

- `surface_speed_m_min`: machine-feasible range for calculate(surface_speed=...).
- `source_range_m_min`: range after applicable scales, before RPM intersection.
- `source`: explicit, tool_material_override, generic_drilling or generic_facing.
- `strategy_scale`, `machine_surface_speed_scale`, min_rpm, max_rpm, rpm_cap.
- `machine_limited`: RPM intersection changed the source range.
- `below_source_minimum`: a generic-only downward adjustment was needed.
- `basis`: supplied_cutting_data, generic_drill_technical_table,
  generic_plastics_proxy, generic_cast_iron_proxy or material_milling_speed_profile.
- `reference_urls`, `warnings`: tuples, serialized as arrays by JSON encoders.

Range fields serialize with minimum/maximum. Source describes data origin, not
verified tool-specific suitability. Adapters omit surface_speed when automatic
mode is selected, pass a complete range when overridden, preserve feed/rev or
feed/tooth separately, and expose speed warnings/source. Never infer a range
from the operation's previous RPM or combine unrelated CAM preset points.

Legacy default_constraints/resolve_defaults behavior is unchanged; the Fusion
adapter explicitly opts into this resolver. Tests cover all seven bundled
materials for HSS/carbide and supported families, source priority, unit conversion,
calibration, cap and minimum-RPM edge cases, and user drill diameters. Tests of
search behavior use explicit inputs and do not validate physical cutting accuracy.
