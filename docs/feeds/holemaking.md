# Drilling, tapping, reaming and thread milling

`mymill_feeds.holemaking` adds hole-making calculations that reuse the machine and material profiles. The agent CLI exposes them as `tap`, `ream` and `thread-mill`.

In the Fusion palette, Drill operations with a tapping cycle and a tap tool, and Thread operations with a thread mill, calculate and Apply. Parameter names and Apply readback were verified in Fusion (2026-10-06) on a throwaway document:

- Tapping writes only `tool_spindleSpeed`; Fusion locks feed to the tap pitch (`TP`) x RPM. Intensity moves within the tap speed range.
- Thread milling writes spindle speed and tool-centre `tool_feedCutting` (lead-in/out 0.6x, transition 1x, plunge keeps Fusion's default). When one radial pass is too heavy it sets `doMultiplePasses`, `numberOfStepovers` and `stepover`. Side and diameter come from the selected `circularFaces`; the major diameter uses modeled thread data when present, otherwise minor + 1.0825 x pitch for internal threads. Computer compensation is required.
- Reaming is still CLI-only.

## Drilling defaults

Material chipload ratios are per cutting edge. Drill families now use feed per revolution = ratio x D x lips (flutes), labelled "Feed per Revolution" in defaults. Drilling speed comes from the generic drilling table (RedLine drill data) rather than milling speeds, falling back to the milling range with a warning for materials missing from that table.

In the palette the drill's feed per revolution comes from the operation, and the search may lower it to fit the spindle: down to half the operation's value, or further to a chip of 0.02 mm per lip (about 0.047 mm/rev for a two-lip 118° drill, the engine's Kienzle floor), with a warning when it goes below half. A drill that still needs more torque than the spindle has fails with the torque it needs and has, the intensity that would fit if one would, and the suggestion to drill a smaller hole first and open it up. On mymill at intensity 50 that lets a 10 mm HSS drill in 6061 with a 0.18 mm/rev preset run at about 0.07 mm/rev, while an 8 mm HSS drill in A36 still needs about 1.8 N m against 1.37. The engine's drill torque runs 1.5 to 1.7 times Sandvik's handbook formula (drills get no helix credit, and the 1.25 wear factor applies), which the calibration session's drill torque test will check.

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

`calculate_reaming` applies the common rule of thumb: speed 1/2 to 2/3 of the drilling speed and feed 2-3x the drill-equivalent feed per revolution. It takes the top of the speed range the spindle can reach and the middle of the feed range, checks torque and power on the annulus between pilot and reamer, and warns when stock per side is outside roughly 0.05-0.3 mm.

## Thread milling

`calculate_thread_milling` uses the basic thread depth (0.5413 P internal, 0.6134 P external), converts the engagement on the circular path into an equivalent straight-cut stepover (internal cuts engage more, external less), evaluates the steady-cut model with radial chip thinning on, and splits into up to four radial passes until deflection and machine limits are met. The feed is reported at the major-diameter contact contour and converted to the tool-centre path; confirm which one your controller expects.
