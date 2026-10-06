# Drilling, tapping, reaming and thread milling

`mymill_feeds.holemaking` adds hole-making calculations that reuse the machine and material profiles. The agent CLI exposes them as `tap`, `ream` and `thread-mill`. The Fusion palette shows a tap-table reference for tapping cycles but does not yet write tapping, reaming or thread-milling parameters; those need live Fusion verification first.

## Drilling defaults

Material chipload ratios are per cutting edge. Drill families now use feed per revolution = ratio x D x lips (flutes), labelled "Feed per Revolution" in defaults. Drilling speed comes from the generic drilling table (RedLine drill data) rather than milling speeds, falling back to the milling range with a warning for materials missing from that table.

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

`calculate_tapping` takes speed from the Tap Productivity / NAA standard (cutting) tap table (`data/tapping_speeds.yaml`), runs at the low end of the range, and sets feed exactly to pitch x rpm. Torque is estimated from first principles: the thread groove removed per revolution is about half the annulus between tap drill and major diameter times the pitch; torque is that volume times specific cutting energy over 2 pi. For standard tap drills this matches the empirical `P^2 D kc / 8000`. Form taps and friction in long threads are not modeled. Titanium uses the commercially pure row; 6Al-4V lists 10-25 SFM.

## Reaming

`calculate_reaming` applies the common rule of thumb: speed 1/2 to 2/3 of the drilling speed and feed 2-3x the drill-equivalent feed per revolution. It takes the top of the speed range the spindle can reach and the middle of the feed range, checks torque and power on the annulus between pilot and reamer, and warns when stock per side is outside roughly 0.05-0.3 mm.

## Thread milling

`calculate_thread_milling` uses the basic thread depth (0.5413 P internal, 0.6134 P external), converts the engagement on the circular path into an equivalent straight-cut stepover (internal cuts engage more, external less), evaluates the steady-cut model with radial chip thinning on, and splits into up to four radial passes until deflection and machine limits are met. The feed is reported at the major-diameter contact contour and converted to the tool-centre path; confirm which one your controller expects.
