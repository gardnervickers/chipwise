# Ramp feed selection

`mymill_feeds.ramp_feed.select_ramp_feed` selects a **tool-center 3D path feed**
from separate cutting and axial ceilings. It replaces copying an axial plunge feed
into a ramp feed when the adapter has explicit ramp geometry and a verified feed
convention. The selector is pure; the panel integration described below uses a
generic shallow helix policy.

For a ramp angle theta measured from the XY plane:

    axial_feed = path_feed * sin(theta)
    path_feed = min(cutting_ceiling, machine_ceiling, tool_ceiling,
                    axial_ceiling / sin(theta))

The tool ceiling is optional. At zero angle the axial ceiling does not bind.
Angles must be in [0, 90); a straight plunge remains a separate phase. A supplied
`tool_max_ramp_angle_deg` is checked before selection; an excessive angle causes
an error rather than merely a slower feed. Missing tool limits remain unknown.

Required inputs are `cutting_feed_ceiling_mm_min`, `axial_feed_ceiling_mm_min`,
`ramp_angle_deg`, and `machine_feed_ceiling_mm_min`. Optional inputs are
`tool_feed_ceiling_mm_min` and `tool_max_ramp_angle_deg`. Every supplied feed
ceiling must be finite and positive.

The cutting ceiling must already include circular compensation and must use the
same 3D tool-center convention. For a bore with known contact diameter, cutter
diameter and pitch per path orbit, `helical_circular_feed` can establish this
ceiling; angle is atan(abs(pitch) / (pi * center_diameter)). Do not apply the
circular factor again. Positive angle describes ramp steepness; motion direction
belongs to the path, not the selected feed magnitude.

The engine's existing milling `plunge_mm_min` may serve as a **heuristic axial
ceiling**, not as a validated axial load limit. An explicit applicable entry-feed
limit is preferable. Neither existing plunge feed nor steady-cut validity proves
that the bottom edges can cut, the tool can ramp, or the actual stock engagement
matches the modeled cut. The caller must record which source supplied each
ceiling, including whether a source value is a chosen feed or a verified limit.

The result exposes selected path and axial feeds, the input ceilings, all tied
`limiting_factors`, `cutting_feed_ratio`, `tool_angle_limit_checked`,
`entry_load_validated=false`, `basis=kinematic_ceiling_selection`, and
`feed_reference=tool_center_3d`. These diagnostics must accompany adapter output.
If an axial/tool/machine cap reduces path feed, the original steady-cut chipload
no longer describes the ramp. No minimum-chipload or ramp-load guarantee exists.

For the reviewed 12.4127 mm contact contour, 6.35 mm cutter and 0.5 mm pitch,
497.312156 mm/min contour-XY cutting feed converts to about 242.984454 mm/min
center-3D feed. With a 74.596823 mm/min heuristic axial ceiling and a higher
machine ceiling, selection stays at that cutting ceiling and gives about 6.376509
mm/min downward travel. This is a kinematic example, not approval of that feed for
the live tool or stock.

Adapter adoption requires verifying the Fusion parameter and generated/post feed
conventions. Preserve source ramp feeds where geometry or conventions are unknown;
do not invent a ramp angle, treat a tool preset angle as a manufacturer maximum,
or automatically increase live operation feeds based on this utility. The adaptive
adapter now supplies configured ramp geometry. Bore geometry is available, but its
descending helix uses the cutting field in the audited operation, rather than the
Ramp field.


## Conservative starting estimate

`estimate_shallow_ramp_feed` is the optional default policy for known shallow
ramps. It passes 50% of an applicable **full-width slotting feed** to the
selector, then applies the independent axial, machine and optional tool limits.
The input `slotting_feed_mm_min` must already be converted to tool-center 3D feed.
An adaptive feed at light radial engagement is not an interchangeable reference.

Eligibility requires `ramp_capable=True` from explicit applicable tool data or
operator confirmation and a known angle greater than zero and at most 3 degrees.
Missing or false capability and other angles raise an explanatory ValueError;
adapters preserve source ramp feed in these cases. The 3-degree cutoff is a
shallow-ramp policy, not a manufacturer maximum; a supplied smaller tool maximum
still rejects the angle. A preset ramp angle is not evidence of capability.

Additional diagnostics are `slotting_feed_reference_mm_min`,
`slotting_feed_fraction=0.5`, `ramp_capability_confirmed=true`, and
`basis=half_slotting_feed_heuristic`. Here `cutting_feed_ratio` compares selected
feed with the original slotting reference, not the halved ceiling. Entry loads
remain unvalidated. A restrictive cap may select a feed below the plunge feed;
there is no rule forcing ramp faster than plunge and no chipload-floor guarantee.
Prefer applicable manufacturer ramp-feed data over this generic estimate.

The policy is an engineering starting estimate. OSG's [helical machining
example](https://faq.osg.co.jp/faq/show/18155?site_domain=en) starts from reduced
catalog slotting conditions and applies the same circular diameter correction. It
uses 70% of catalog RPM and 70% of catalog feed per revolution, rather than our
50% feed policy at the existing RPM. That source supports reducing slotting
conditions, not a universal assurance for our fraction or the user's cutter.

For the reviewed bore this policy would select approximately 121.49 mm/min
center-3D feed and 3.19 mm/min axial feed. This is only an illustration: the live
T22 tool currently lacks confirmed ramp capability, so its existing source ramp
feed should remain preserved until that prerequisite is established.

## Verified adapter mapping caveat

A diagnostic post and cached LinuxCNC post of the reviewed Fusion Bore operation
showed descending helical arcs classified as `MOVEMENT_CUTTING`, using the
corrected cutting feed (242.9 mm/min). They did not use the 74.6 mm/min Ramp
field. The posted program used G94 with F242.9 on the descending helix, and its
entry move used the entry feed. Thus the geometric examples above do not describe
the actual motion controlled by that operation's Ramp field. Applying an estimate
to `tool_feedRamp` alone would not change its descending helix. This observation
is specific to the audited operation/configuration; adapters must verify the
actual phase mapping and compensation ownership before changing a feed. A future
compensation-mode change requires another generated-path/post check.


## Adaptive panel integration

The panel consumes `operation_context.ramp` for native `adaptive` and
`adaptive2d`: `enabled`, `type`, `angle_deg`, `min_center_diameter_mm`,
`max_center_diameter_mm`, `taper_angle_deg`, `max_stepdown_mm`,
`source_feed_mm_min`, and `feed_reference`. Only enabled `helix` entries with
known `tool_center_3d` convention, nominal angle in (0, 3], positive ordered
center diameter bounds and known nonnegative taper are estimated. Generic flat and
single-flute end mills are eligible. Other tool families/entry types retain source
feed. No valid source means the preset omits the ramp field. The adapter must
allow partial presets. A hidden tool preset angle is not operation geometry.

This integration explicitly assumes a generic center-cutting tool; it does not
require an extra confirmation workflow or claim catalog-confirmed capability. The
existing `estimate_shallow_ramp_feed` API still requires confirmed capability.

Resolve the slotting-profile chipload range independently, interpolate it using
aggressiveness, and compute peripheral XY feed as cutting RPM * teeth * chipload.
This full-width reference does not use the adaptive result's radial chip thinning.
Optimize only chipload within that range at fixed cutting RPM, full cutter width
and configured pitch ceiling as reference DOC, checking the existing power,
torque, feed and deflection constraints. An infeasible reference preserves source
feed. This is a steady full-width load proxy, not a bottom-edge entry-load model.
No separate ramp spindle speed is selected. The ramp cutting ceiling is:

    full_width_slotting_feed * min_center_D / (min_center_D + cutter_D)

This new generic policy uses the already reduced slotting profile directly,
without an additional 50% factor. The older strict helper retains its separate
half-feed policy. The circular correction uses the minimum configured center
diameter. This XY ceiling is conservatively used as total 3D feed, without a
cosine speed increase. To bound axial velocity at smaller circles, assume pitch
does not exceed pi * max_center_D * tan(nominal_angle) / sqrt(1 -
(tan(nominal_angle) * tan(taper))^2), additionally capped by an explicit maximum
ramp stepdown. The worst axial angle is atan(pitch / (pi * min_center_D)). The
pitch bound accounts for taper's radial travel; omitting radial travel when
converting pitch to axial fraction conservatively overestimates that fraction.
Incompatible angle/taper combinations preserve source. These are
configured-envelope assumptions, not verified generated geometry; contour entries,
engagement transitions and stock are not modeled.

Apply independent machine path-feed and engine-plunge axial ceilings. Thus a large
shallow helix may exceed plunge feed, but a tight helix can select less. For the
reviewed T22 with 497.312156 mm/min slotting reference and configured minimum
center diameter 3.175 mm, the estimate is about 165.77 mm/min before other caps.
Generated radii were larger, but they are not available to this policy. No speedup
is forced by ignoring the configured minimum. Steady-cut optimization, cutting
RPM, cutting feed and plunge feed are unchanged.

Top-level `ramp_feed` reports `status` (`estimated`, `preserved`, `unavailable`),
`reason`, `path_feed_mm_min`, source feed and capability/load flags. Estimated
results additionally include selector ceilings/limiting factors, slotting
reference feed/chipload/RPM, reference DOC/WOC and modeled loads, circular factor,
configured diameter/taper bounds, nominal and conservative axial angles, pitch
ceiling and assumption bases. `axial_feed_mm_min` is an upper-bound estimate, not
the measured downward feed. Warnings explain generic capability and plunge-ceiling
assumptions. Source tests verify this contract; live regeneration/post validation
and physical machining acceptance are separate.