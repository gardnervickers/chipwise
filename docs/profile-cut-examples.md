# Cutting-profile example coverage

`tests/test_profile_cut_examples.py` exercises the real Rust calculator with the
frozen `tests/fixtures/mill-config` machine and tool catalog. It does not read the
live catalog or write Fusion, add-in runtime configuration or a controller.

These examples establish numerical behavior for explicitly selected envelopes.
They are not approved physical cutting recipes. In particular, the example
50 mm face mill's insert limits, the chamfer's cone and tip geometry, and the
finishing widths are declared inputs. They have not been measured from stock or
verified against the exact cutter manufacturer's data.

## What the examples check

The profile selects an envelope for speed, chipload, axial depth and radial
engagement. The optimizer jointly chooses those variables within machine and
tool limits. The load slider adds a ceiling on modeled average tangential force
relative to the same full-envelope reference: Chill is 35%, Normal 75%, and Heavy
100%. The reference must remain stable across slider changes and recalculation.
A narrower or shallower cut may retain its useful feed; individual settings do
not all have to decrease together. Cutting-data floors remain in force.
Tapping and reaming expose process-specific speed selection instead: their
diagnostics make no force-budget claim, and lowering RPM does not imply lower
cutting torque. Thread milling keeps pitch and thread geometry fixed while
re-solving feed and radial passes against its force budget.

Correctness here means the returned recommendation satisfies its declared
profile, explicit geometry, mechanical bounds and numerical identities. Tests
assume deterministic input profiles and a fixed seed. Stock engagement, fixture
strength, transient loads, chatter, tool condition and actual toolpath motion
remain outside that claim. When the selected native backend or required input
is unavailable, the model must produce a visible failure. Missing input is not
permission to invent an engagement or substitute another calculator.

## The 39-cut matrix

| Examples | Explicit modeled situation | Principal check |
| --- | --- | --- |
| `adaptive-al-short`, `adaptive-al-light`, `adaptive-al-chill` | 6.35 mm carbide in aluminum; roughing, selected wall finishing, and three load levels | Profile override wins; load budget and full-envelope reference remain stable. |
| `adaptive-long-reach`, `adaptive-steel` | Longer declared reach; 1018 steel | Reach and material are real model inputs. |
| `adaptive-single-flute`, `micro-al`, `small-hss-steel`, `large-bullnose` | Single flute, 0.794 mm cutter, small HSS and declared corner-radius tools | Flute counts, short flute limits, tool material and geometry affect the model. |
| `wall-finish-025`, `wall-finish-010` | Declared 0.25 mm and 0.10 mm radial engagement | Fixed engagement is preserved and labeled; a contour name does not measure WOC. |
| `contour-heavy`, `contour-full-slot` | Contour explicitly assigned roughing or slotting | Explicit profile wins over the finishing suggestion; slotting width is the full diameter. |
| `slot-al`, `slot-steel`, `locked-slot-chill` | Full-width aluminum/steel; a fully fixed cut | Joint solve remains within limits; an impossible load reduction fails without lowering the chip floor. |
| `face-50-declared`, `face-low-limit`, `face-one-level`, `face-missing-data` | Declared 50 mm insert mill; low axial limit; fixed 2 mm depth; omitted insert data | Insert cap and provenance survive; missing data is actionable. Arithmetic depth levels are kept distinct from generated passes. |
| `floor-flat`, `ball-surface`, `ball-above-equator` | Floor finish and ball geometry below/above the equator | Floor envelope, contact diameter and speed identity. The above-equator case is a geometry boundary check, not a shallow-finishing recommendation. |
| `chamfer-edge`, `chamfer-chill` | Explicit 90° cone, 0.5 mm tip and 0.2 mm axial contact | Contact diameter and supported force budget, rather than nominal shank diameter. |
| `bore-large`, `bore-near-cutter`, `bore-pilot-clearance` | Explicit circular contact diameter; narrow center path; no center clearance | Modeled contour XY feed converts to programmed tool-center 3D helix feed at equal orbit time; pitch and impossible clearance are checked. |
| `drill-al-6`, `drill-steel-6`, `drill-large-torque`, `drill-deep`, `spot` | Twist/spot drilling, material changes, large drill and deep hole | Feed per revolution, material data, machine feasibility and deep-hole policy; depth is not a milling stepdown. |
| `tapping`, `thread-mill` | Declared thread geometry and an actual tap or thread mill | Synchronized tapping or radial thread passes; thread feed includes the 3D helix, while thread geometry is preserved. An ordinary end mill is not a supported thread-form tool. |
| `brass-profile`, `cap-and-min`, `inches-equivalent`, `missing-native` | Brass, conflicting/hard DOC limits, equivalent inch record and unavailable backend | Material independence, automatic tool-depth cap, unit equivalence and visible native failure. |

Every supported milling/drilling result also checks finite JSON, RPM/feed limits,
DOC/WOC bounds, effective-diameter surface speed, feed per revolution/tooth,
material removal rate and the applicable deflection ceiling. The tests use
relationships and broad envelopes rather than freezing an old part's feed.
The small HSS/steel roughing example deliberately requires a deflection failure.
The A36 drill and spot fixtures declare exact feeds and speeds: their Heavy
result must fit, while a reduced same-envelope force budget must fail visibly.
The fixed chamfer also deliberately exercises an infeasible Chill budget.
Supplementary cases cover declared reaming stock, missing/incompatible pilots,
source-data preservation, profile compatibility and planar circular finishing.
Automatic face-milling speed is also exercised without a fixed speed or fixed
depth: the optimizer can select the exact 2 mm declared depth ceiling at all
three load anchors while preserving the same load reference. The speed source
must remain visibly generic facing data, rather than insert-grade certification.

## Helical feed references

For the new Bore and Thread milling profile plans, the cut model reports
peripheral contour feed projected into XY. The applied Fusion feed is the total
3D tool-center speed along the helix. The matrix checks both quantities and the
shared orbit time independently from the converter's implementation.

For a declared internal contact diameter `D`, cutter diameter `d`, pitch per
orbit `P` and modeled contour XY feed `V`, the orbit time is `T = pi * D / V`.
The center path has XY circumference `pi * (D - d)` and 3D length
`hypot(pi * (D - d), P)`. The programmed feed must equal that 3D length divided
by `T`. Its axial component is `P / T`. This matters particularly when the bore
diameter is close to the cutter diameter: the small center circle does not
remove the axial motion from the commanded feed.

The public result identifies `model_feed_reference = contour_xy` separately
from `feed_reference = tool_center_3d`, supplies helical conversion metadata, and
writes the converted 3D feed once. The specialized thread result's legacy planar
center-feed field retains its XY meaning. A validated planar finishing circle
continues to use XY tool-center feed, with no invented helix pitch.

These assertions implement the applied-feed contract supported by the separate
native Bore motion/time audit accompanying this change. They are not a
replacement for inspecting generated motion in other Fusion operation types.

## Manufacturer sanity check

The broad policy directions agree with the following primary manufacturer
guidance, inspected on 2026-11-07. These references do not certify Chipwise's
generic profile ratios for the fixture tools.

- Harvey Performance distinguishes peripheral engagement from a full-width
  slot, and describes high-efficiency roughing as smaller radial engagement
  with greater axial engagement. Its finishing discussion uses smaller radial
  engagement than heavy peripheral roughing. This supports offering distinct,
  overridable profiles; it does not establish the unknown engagement of a
  particular Fusion contour. [Depth of Cut: Peripheral, Slotting, and HEM
  Approaches](https://www.harveyperformance.com/in-the-loupe/depth-of-cut/).
- Sandvik describes full slotting as demanding, and calls out deflection,
  rigidity, overhang and chip evacuation. It also distinguishes conventional
  slotting from trochoidal methods. A deep, narrow profile is therefore not
  interchangeable with full-width slotting merely because both remove rough
  stock. [Groove or slot
  milling](https://www.sandvik.coromant.com/en-us/knowledge/milling/groove-or-slot-milling).
- Harvey explains that a ball nose's effective cutting diameter changes when
  axial depth is less than its radius, requiring compensated speed. The model
  geometry tests cover this no-tilt case; they do not establish contact on an
  arbitrary sloping surface. [Ball Nose Milling Strategy
  Guide](https://www.harveyperformance.com/in-the-loupe/ball-nose-milling-strategy-guide/).
- Sandvik treats hole diameter, pitch and feed as separate circular-ramping
  considerations, and distinguishes peripheral feed from programmed tool-center
  feed. It also identifies cutter geometry as a factor in maximum ramp angle.
  A feed calculation alone does not establish a cutter's ramp capability. The
  existing 2° setting should remain a user/programmed input when that capability
  is unknown. [Ramping: two axis linear and
  circular](https://www.sandvik.coromant.com/en-us/knowledge/milling/milling-holes-cavities-pockets/ramping).
- Autodesk defines separate drilling-cycle motion, including the `reaming`
  cycle. The specialized public examples therefore provide an explicit cycle,
  rather than treating the selected tool alone as proof of that motion.
  [Autodesk post processor cycle
  reference](https://cam.autodesk.com/posts/reference/cycles.html).

## Evidence still required in Fusion

Headless calculations cannot establish the following behavior:

- Which pass parameters are enabled/editable in each actual operation; whether
  DOC/WOC is a command, fixed geometry, helix pitch or declared engagement.
- Apply/Cancel rollback, operation isolation, regeneration acceptance and
  repeated Apply without parameter or reference-budget drift.
- Actual facing depth levels and XY traverses at boundary depths; arithmetic
  `ceil(total_depth / stepdown)` alone is not a generated-toolpath pass count.
- Adaptive nominal versus peak engagement, and preserving their deviation
  relationship after Apply.
- Preserving ramp angle, converting 3D/XY/circular feeds once, and keeping drill
  cycle geometry and synchronized thread pitch intact.
- Profile/slider persistence, stale-result rejection, edited values and stable
  accordion/scroll behavior.

Physical cutting acceptance remains separate from both numerical checks and
Fusion regeneration.
