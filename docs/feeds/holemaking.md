# Drilling, tapping, reaming and thread milling

`mymill_feeds.holemaking` adds hole-making calculations that reuse the machine and material profiles. The agent CLI exposes them as `tap`, `ream` and `thread-mill`.

In the Fusion palette, Drill operations with a tapping cycle and a tap tool, and Thread operations with a thread mill, calculate and Apply. Parameter names and Apply readback were verified in Fusion (2026-10-06) on a throwaway document:

- Tapping writes only `tool_spindleSpeed`; Fusion locks feed to the tap pitch (`TP`) x RPM. Intensity moves within the tap speed range.
- Thread milling writes spindle speed and tool-centre `tool_feedCutting` (lead-in/out 0.6x, transition 1x, plunge keeps Fusion's default). When one radial pass is too heavy it sets `doMultiplePasses`, `numberOfStepovers` and `stepover`. Side and diameter come from the selected `circularFaces`; the major diameter uses modeled thread data when present, otherwise minor + 1.0825 x pitch for internal threads. Computer compensation is required.
- Reaming is still CLI-only.

## Drilling defaults

Twist drills take their feed per revolution from RedLine's drill feed tables (`data/generic_drilling_feeds.yaml`), in the [drills technical information](https://www.redlinetools.com/customer/docs/RedLineToolsDrillsTechInfo.pdf) the drilling speed table cites:

- HSS drills take the band for their diameter from "High Speed Steel Drills Feed Rate Per Revolution Based on Cut" (1/16-1/8, 1/8-1/4, 1/4-1/2, 1/2-3/4, 3/4-1 and over 1 in; a band includes its upper size) at the light, medium or heavy rate RedLine's HSS drill table gives the material: medium to heavy for aluminum, low-carbon steel, brass and plastics, medium for 4140, titanium, cast iron and stainless. A 6.35 mm drill in 1018 gets 0.076-0.178 mm/rev.
- Carbide drills take the feed per lip from the general-purpose carbide drill table (printed page 263) at 1/8, 1/4, 1/2, 3/4 and 1 in, interpolated between those sizes. A 6.35 mm drill in aluminum gets 0.152 mm/rev. The non-ferrous rows stop at 1/2 in, and larger drills keep the 1/2 in feed. High-silicon aluminum, which the table does not list, takes half the aluminum feed, about the ratio in RedLine's table for its high-performance aluminum drills.
- A drill smaller than a table's first size (1/16 in for HSS, 1/8 in for carbide) takes feeds in proportion to its diameter. The tables are for two-lip drills, and feed per revolution scales with the lip count.

Spot drills, and materials without a row, use the material's chipload ratio x D x lips (flutes). A tool's exact chipload override replaces either. Defaults label the drill feed "Feed per Revolution", and results that use the table name its row. `calculate` lets the feed fall below the table to fit the spindle, as the palette does below, and warns when it does. Drilling speed comes from the generic drilling table (RedLine drill data) rather than milling speeds, falling back to the milling range with a warning for materials missing from that table.

In the palette the drill's feed per revolution comes from the operation: its feed per revolution, or its plunge feed over its spindle speed. An operation with neither takes the table's maximum, with a note naming the row; a spot drill without one asks for it. An operation's feed more than 10% above the table's maximum gets a warning to check it against the drill maker's feed. The search may lower the feed to fit the spindle: down to half its value, or further to a chip of 0.02 mm per lip (about 0.047 mm/rev for a two-lip 118° drill, the engine's Kienzle floor), with a warning when it goes below half. A drill that still needs more torque than the spindle has fails with the torque it needs and has, the intensity that would fit if one would, and a pilot hole or steps that would fit (below). On mymill at intensity 50 that lets a 10 mm HSS drill in 6061 with a 0.18 mm/rev preset run at about 0.07 mm/rev, while an 8 mm HSS drill in A36 still needs about 1.8 N m against 1.37. The engine's drill torque runs 1.5 to 1.7 times Sandvik's handbook formula (drills get no helix credit, and the 1.25 wear factor applies), which the calibration session's drill torque test will check.

## Pilot holes and stepped drilling

A twist drill opening a pilot hole cuts only the ring outside it. At the same feed per revolution it needs `1 - (d/D)^2` of its solid-hole torque and power for a pilot of diameter d, and `(D - d) / D` of the thrust: a 10 mm drill after a 6 mm pilot needs 64% of the torque and 40% of the thrust. `calculate` and the agent CLI's `recommend` take `pilot_diameter_mm` (`--pilot-diameter-mm`), and drill cards in the palette have a Pilot hole field. The pilot must be smaller than the drill, and spot drills take none.

When a drill needs more torque than the spindle has, the failure says how to drill the hole in steps (`holemaking.pilot_plan`). The drill's torque at the chip it failed at scales with the area each drill removes, and each smaller drill runs at the same cutting speed, so at a higher RPM, where the spindle may have less torque. One pilot fits when it is large enough that opening it fits and small enough that drilling it does; the suggested range also stays between 15% of the drill's diameter, about its web, and 85% of it, since a pilot much closer to the drill's size leaves only the corners of its lips cutting. Without a single pilot, two or three smaller drills step the hole up in equal areas, sizes rounded to 0.1 mm. On mymill at intensity 50 an 8 mm HSS drill in A36 needs about 1.8 N m against 1.37, and takes a 3.9-6.8 mm pilot; a 10 mm drill needs about 2.8 N m and steps up through 5.8 and 8.2 mm drills. A hole that would take more than four drills is better milled.

## Deep holes

Holes three or more diameters deep get step reductions from the Irwin/Unibit metal drilling reference guide (<https://images.toolsid.com/unibit/items/pdf/reference-guide.pdf>):

| Depth / D | Speed | Feed |
|---|---|---|
| 3 | -10% | -10% |
| 4 | -20% | -10% |
| 5 | -30% | -20% |
| 6 | -40% (table: 35-40%) | -20% |

Deeper holes use the 6xD row and a warning. `calculate` uses the maximum DOC as hole depth and does not derate explicit speed or feed inputs. The palette applies the reduction when an optional hole depth is entered, to automatic speed and to the feed-per-revolution limit.

## Tapping

`calculate_tapping` takes speed from the Tap Productivity / NAA standard (cutting) tap table (`data/tapping_speeds.yaml`), runs at the low end of the range, and sets feed exactly to pitch x rpm. Torque is estimated from first principles: the thread groove removed per revolution is about half the annulus between tap drill and major diameter times the pitch; torque is that volume times specific cutting energy over 2 pi. For standard tap drills this matches the empirical `P^2 D kc / 8000`. Form taps and friction in long threads are not modeled. Titanium uses the commercially pure row; 6Al-4V lists 10-25 SFM. The chip on each chamfer tooth is the thread depth the tap cuts, (D - d) / 2 for tap drill d, shared by the chamfer threads times the flutes: for a standard tap drill (d = D - P) that is P / 2, and a larger tap drill gives a shallower thread, a thinner chip and less torque. `calculate_tapping` takes `tap_drill_mm`, and the palette passes the operation's `tap_drill_mm` when the add-in sends one (D - P otherwise). When a tap needs more torque than the spindle has, the palette says how much it needs and has, suggests thread milling, which takes a small fraction of the torque because the cutter takes one thin chip at a time, and names a belt range that has the torque at a slower speed if the machine profile lists one. On mymill an M6x1 tap in 1018 needs about 2.65 N m against 1.83.

## Reaming

`calculate_reaming` applies the common rule of thumb: speed 1/2 to 2/3 of the drilling speed and feed 2-3x the drill-equivalent feed per revolution. That drill feed is the material's chipload ratio x D x 2 lips, as for spot drills, not the RedLine drill feed table twist drills now use, which mostly runs higher (about twice as high for HSS). It takes the top of the speed range the spindle can reach and the middle of the feed range, checks torque and power on the annulus between pilot and reamer, and warns when stock per side is outside roughly 0.05-0.3 mm.

## Thread milling

`calculate_thread_milling` uses the basic thread depth (0.5413 P internal, 0.6134 P external), converts the engagement on the circular path into an equivalent straight-cut stepover (internal cuts engage more, external less), evaluates the steady-cut model with radial chip thinning on, and splits into up to four radial passes until deflection and machine limits are met. The feed is reported at the major-diameter contact contour and converted to the tool-centre path; confirm which one your controller expects.
