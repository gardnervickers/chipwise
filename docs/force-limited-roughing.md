# Force-limited roughing

The guided workbench selects a roughing strategy, sets feed from cutter engagement and available clear travel, and checks the highest sampled force against an operation limit in newtons. Open **Force limit** on a generated roughing operation. Enter a limit, compare, and inspect the time, feed range, peak location and trace. Applying the result stores its strategy and its limit as one undoable edit.

## What the production check establishes

For a supported solid flat end mill, the native planner replays stock removed by earlier operations and setups in order. It samples each chord at its ends, midpoint, and additional positions based on cutter radius and travel distance. The model uses straight, equally spaced teeth. At each sampled pose it adds coincident tooth-force magnitudes and takes the maximum over spindle phase. That gives a conservative resultant-force estimate **within the discretized model**. The tool and material profile supply a specific-cutting-force ceiling, a force factor and a minimum feed-per-tooth for the schedule. The end-face load uses a radial-contact bound and an estimated thrust component.

Each candidate retains its original feed as a ceiling. Chipwise groups consecutive loaded motions at one programmed feed when their force ceilings and chip-load floors overlap. Before changing that feed, it looks for motion whose complete cutter sweep is clear in both the plan and the rounded NC program. It works forward and backward over that travel using the machine profile’s acceleration in mm/s². A missing value uses the 500 mm/s² planning default. Rapids, reversals and machine-state changes interrupt the available travel. When the allowed feed intervals conflict inside a cut, the report counts a controller-limited transition. LinuxCNC uses G61 exact-path control for the scheduled moves and handles corner speeds and physical acceleration. The post restores G61.1 exact-stop mode afterward. [LinuxCNC path control](https://linuxcnc.org/docs/stable/html/gcode/g-code.html#gcode:g61)

The native planner replays the installed feed schedule. The post verifier separately interprets the emitted coordinates, feeds, spindle speed, direction and path-control mode against reconstructed stock. For LinuxCNC, stock-producing moves before a capped operation use exact stop (G61.1), including the earlier setups that supply its incoming stock. The capped operation uses exact path (G61). Subsequent ordinary operations resume the requested path mode. Failed checks exclude the candidate. An infeasible saved force limit blocks posting and the operation reports the reason. Scheduled times are nominal and omit controller lookahead and acceleration time.

For mesh roughing on rectangular stock, Automatic uses offset contours and clears accessible stock edges before interior passes. Explicit Adaptive steers along the remaining-stock boundary, using lines and arcs. Its per-layer report distinguishes ordinary engagement, confined cuts and residual material. A link can use the cutting feed where a previous sweep proves the cutter and holder can follow it through clear stock. Other links retain their entry feed. Stock and gouge checks still apply. A separate geometric check samples level cutting motions, including leads and links, against the stock left by previous motions. A near-full-width run of at least one cutter diameter disqualifies a comparison candidate, even if reducing feed would meet the force limit. The comparison reports the longest sampled distance and witness, including shorter entry contacts. If the initial depth choices all fail, the search tries up to three intermediate offset stepdowns between quarter and half depth. It first considers an equal three-way split rounded up to the stock comparison resolution, and independently compares the remaining stock at that depth. Coordinate rounding can make one depth pass and a shallower neighbor fail. The fastest qualifying candidate found wins by nominal motion time.

On recognized parts, a later bore operation can take responsibility for an enclosed recess. Chipwise checks each depth against the area its cutter can clear from solid. Rough stock then skips that recess, so it can keep cutting the surrounding stock. Disabling the bore or changing its tool or depth causes the planner to check that choice again.

The force result applies to the verified setup sequence and sampled geometry. Peaks between poses, angular/radial discretization, tool helix and runout, wear, centre-web behavior and machine vibration can change measured forces. Machine-specific force limits require coefficients and measurements for the actual tool, material and operating conditions.

Coordinate rounding can leave a thin radial sliver on a wall that the native path cleared. The current side-cutting model charges nominal chip thickness over the detected axial contact. On very short reversals this can overestimate the load and exclude a candidate. The verifier keeps these contacts in its stock history.

[Native force law](../crates/chipwise-cam/src/force_limit/law.rs) · [Feed scheduler and native replay](../crates/chipwise-cam/src/force_limit.rs) · [Posted-program replay](../crates/chipwise-cam/src/verification/posted_force.rs)

## Runnable fixed-feed fixture

The [raster experiment](../cam/acceptance/force_limited_raster.py) generates three candidate paths sweeping the same 20 × 9 mm rectangle to a 2 mm depth. It decodes each candidate's G-code with `chipwise-gcode` and replays its motions against stock with `chipwise-engagement`. The checker verifies complete row coverage, reports peak force and source line, and compares the sampled peak with a continuous geometric bound specific to these full-span rows. Each candidate starts from fresh stock.

The fixture uses a 6 mm flat end mill with two opposed straight flutes, 600 mm/min feed and 5,000 rpm. With at most one tooth engaged, the illustrative resultant is axial engagement times chip thickness times the magnitude of two shear coefficients (1,000 tangential and 300 radial N/mm²). This synthetic law assumes zero axial force, rubbing and runout. It tests the planner and checker independently of material calibration.

| Stepover | Peak from simulation | Analytic peak | 100 N budget |
| --- | ---: | ---: | --- |
| 3.00 mm | 125.28 N | 125.28 N | Over |
| 1.50 mm | 108.50 N | 108.50 N | Over |
| 0.75 mm | 83.02 N | 82.87 N | Accepted |

The 0.15 N difference on the lightest pass comes from the 0.5° angular sectors. Acceptance uses the larger of the two figures. A regression doubling the feed in posted G-code makes the previously accepted path exceed the budget.

```sh
nix develop -c cargo build --release --locked -p chipwise-gcode -p chipwise-engagement
nix develop -c python cam/acceptance/force_limited_raster.py --limit-n 100
```

## What the challenges established

Independent tests progress from fixed-depth slotting and changing stepover to disconnected stock, crossed cuts, trochoidal re-entry and hollow and stacked cutters. For a hollow cutter with a 4 mm outer radius and 2 mm inner radius, the engaged angle starts at 360°, falls to 300° after 2 mm of lateral travel, and reaches 180° after 4 mm. The inner edge is cutting fresh stock only while part of the original core remains in its path. The compound-cutter traverse converged to 200.953 mm³ against 201 mm³ of independently calculated removal at 0.125° sector spacing.

The 3D cases use fixed-axis XYZ motion, including a helix, a second-side cut, and a helical ball mill entering a sloped blank with a pilot hole. For the last case the fine model predicted a 213.00 N peak against 212.71 N from an independent high-resolution surface integral using the same coefficients. That comparison isolates geometric and numerical error.

For a physical check, three full-slot records supplied calibration coefficients for a 6 mm four-flute, 48° helix cutter in Al7030. We froze those coefficients and predicted seven separate side cuts. Mean absolute peak error was 6.98 N (mean absolute percentage error 7.69%). The worst relative underprediction was 14.04%, with 76.10 N predicted and 88.53 N measured. Even a case with peak magnitude within 1.23% missed mean axial force magnitude by about 10 N. These data cover steady milling. Transient entries, shaped cutters and the user's tooling require separate calibration and validation. The regression includes the measured summaries, original-record hashes and an option to reproduce the summaries from source. [Comparison script](../cam/acceptance/measured_side_force.py) · [Experiments and acquisition method](https://doi.org/10.1016/j.dib.2024.110703) · [Dataset](https://doi.org/10.5281/zenodo.10613521)

```sh
nix develop -c python cam/acceptance/measured_side_force.py
```

## Calibrated edge-model extension

A calibrated explicit-edge model can estimate the peak vector resultant on the tool in newtons. At each tool pose, sum the XYZ forces on all engaged cutting edges at the *same* spindle angle. Take the vector magnitude, then maximize over spindle angle and along the path. This covers the case where spindle phase at entry is unknown. At a rapid change of engagement, evaluate tooth motion through the changing stock over the revolution. A frozen-pose calculation assumes contact changes slowly over one tooth passage. A lateral-force or bending-moment limit would be a separate input for a deflection objective. Chipwise's existing profile force budget uses average tangential force. Preserve that metric and its existing callers. [Current force budget](../crates/chipwise-feeds/src/cut_profiles.rs)

For a machine-specific calibration, start with one flat end mill and one material in stable, fixed-axis milling. Characterize the flank with controlled feeds and immersions. Include separate end-cutting data before assessing ramps or plunges with that tool. Fit coefficients on calibration cuts and compare predicted and measured XYZ forces, including peaks, on held-out slots, corners, and trochoids. Record the operating range and the observed prediction error. A model limit applies under the assumed tool condition, motion and stock. A physical limit also needs a justified allowance for model error and operating variation.

## Interfaces

| Component | Input and result |
| --- | --- |
| Tool geometry | A common tool frame, rotating cutting envelope, clearance geometry, and active edge curves. Standard cutters can generate these from dimensions. A form cutter may need an explicit meridian and tooth positions. A body profile can support clearance and stock queries even when edge data is incomplete. |
| Engagement | Query evolving stock for the contacting portions of flank and end edges by height and azimuth. Preserve disconnected regions, local radius and surface orientation. The current angular union, maximum depth, and volume per millimetre remain useful display summaries. |
| Cutting forces | Combine local contact, uncut chip thickness, tooth geometry and phase, feed, RPM, and coefficients for the cutter/material pair. Sum tangential, radial and axial contributions in a common frame. The evaluator must identify unsupported operations and inputs outside calibration. A tapping or forming process can share tool geometry while requiring different mechanics. |
| Planner and verifier | The planner may explore several candidates from the same stock. Only an accepted move advances that stock. The verifier independently replays the chosen program from the original blank. Chipwise's LinuxCNC readback already provides motion, arcs, modal feed, spindle speed and direction, tool number, and source line. [Readback segment](../crates/chipwise-gcode/src/contract.rs) |

This decomposition follows the distinction between the rotating envelope and the cutting edge in mechanistic milling models. [Engin and Altintas, generalized helical end-mill model](https://www.malinc.com/wp-content/uploads/2014/06/GeneralTool_Endmill.pdf)

## Fixed-feed path generation

Hold cutting feed and RPM fixed while evaluating candidates. Retain the operation's specified entry feed. At an overloaded location, try changing stepover, stepdown, entry, link routing, or trochoid radius and advance. Require candidates to clear the same target to the same allowance and satisfy existing gouge and clearance checks. If none meet the budget, report the limiting move. An air-cutting detour that leaves required stock behind is an incomplete operation.

The simulator should report the worst location, NC line, local feed and RPM, peak force and limiting component or cutting edge. Check entries, links, reversals, and transitions between blocks as well as steady passes. Unknown contact or a missing force model makes that region unverified. A coarse trace establishes a sampled maximum. Claiming a modeled upper bound additionally requires bounding the intervals between samples, including numerical and chord approximation error. Recalculation of only the apparent peak cannot rule out a narrow peak elsewhere.

Use the bracket roughing path as the first regression. Its shallow helix reached 180° with about 0.020 mm axial contact at a programmed 382 mm/min. The raster link reached about 176° with 4.125 mm axial contact at 2,549 mm/min. The two moves exercise different cutting edges and very different feeds. First compare the force prediction to an independent reference. Then require the planner to find a lower-peak path for the same stock removal under a test budget between the two candidate peaks, and verify that result from posted G-code.

## Comparing candidate strategies and force laws

A candidate strategy is a Python callable yielding pairs of labels and posted G-code programs. Pass it to `try_strategy(strategy, law, limit_n, metric, binaries, directory)`. The checker starts each candidate with fresh stock, checks row coverage and modal cutting feed/RPM, and records the largest sampled force and continuous row bound. An unsupported proof makes that candidate ineligible. A custom law supplies `name`, `metric`, `requires_detail`, `evaluate(reading, segment, tool)` and, to certify the raster, `row_bound(segment, tool, advance, depth)`. [Force laws](../cam/acceptance/engagement_force.py) · [Strategy runner](../cam/acceptance/force_limited_raster.py)

| Fixture law | Budget metric | What it evaluates |
| --- | --- | --- |
| `straight-shear` | `peak` | A flat mill with two opposed straight teeth in lateral cutting. Each contacting angular sector contributes its local axial depth and feed-dependent chip thickness. |
| `sector-flux` | `peak` | A synthetic 3D effective-radius model. It distributes fresh volume per unit travel among equal-pitch teeth, resolves simultaneous tooth forces into one frame, and maximizes their summed magnitude over the supplied piecewise-constant angular field. |
| `specific-energy` | `mean` | Work per revolution divided by travel at the reference radius. It gives a cycle-mean equivalent tangential force for a supported envelope. |

For example, `python cam/acceptance/force_limited_raster.py --force-law sector-flux --metric peak --limit-n 100` tries the supplied raster candidates. Each law uses illustrative coefficients. A cycle-mean result can satisfy a mean-force budget only. The continuous proof applies to the fixed cutter and the verified full-span straight rows in this fixture.

## Explicit cutting edges over JSON lines

The `chipwise-engagement` JSON-lines program can install a named force model alongside its stock and tool-tip chords. The model describes individual teeth and the physical edge stations represented by each quadrature point. Use the exact tool descriptor that appears in the corresponding move. A named model can then serve many requests with different modal feeds and spindle speeds. [Native force evaluator](../crates/chipwise-engagement/src/edge_force.rs) · [Session adapter](../crates/chipwise-engagement/src/descriptor/force.rs)

This two-line input describes a one-tooth flat cutter taking a 2 mm-deep slot. The single station represents the full 2 mm edge in this uniform fixture. The second line requests force at one pose.

```jsonl
{"stock":{"min":{"x":-10,"y":-4,"z":-3},"max":{"x":10,"y":4,"z":0}},"moves":[{"from":[-15,0,-2],"to":[15,0,-2],"kind":"cut","dir":1,"tool":{"shape":"flat","radius":3,"fluteLength":8}}],"forceModels":{"slot":{"tool":{"shape":"flat","radius":3,"fluteLength":8},"rotation":"clockwise","coefficients":{"shearNPerMm2":[1000,0,0],"edgeNPerMm":[10,0,0]},"teeth":[{"phaseOffsetRad":0,"stations":[{"radiusMm":3,"heightMm":1,"phaseOffsetRad":0,"normal":[1,0],"widthMm":2,"edgeLengthMm":2}]}]}}}
{"samples":[{"index":0,"fraction":0.5,"force":{"model":"slot","feedMmMin":600,"rpm":5000,"phases":360}}]}
```

Each force result appears in `results[i].force`. `mean.forceWorldN` gives the signed XYZ reaction on the tool, averaged over uniformly spaced shaft phases. `mean.torqueNm` is mean signed torque about the tip-to-spindle axis. `peakNormN` is the largest sampled vector magnitude. `peakPhaseRad` and `peak` identify its shaft phase, XYZ force and torque at that same phase. This example gives a 260 N peak with 0.78 N·m torque. For a geometry-only sample, omit `force`.

Coefficients are signed triples in the local basis of opposing rotation, opposite the outward meridian normal, and the meridian tangent. `widthMm` is the projected width in the radial/axial meridian. `edgeLengthMm` is the actual spatial edge length. Give each tooth its initial phase and each station its additional phase offset along that tooth, in radians about the tip-to-spindle axis. `clockwise` and `counterclockwise` describe rotation viewed from the spindle. The meridian `normal` has radial and axial components and must be unit length.

An evenly pitched set of geometrically identical teeth defaults to one passage every `1/toothCount` revolutions. For a variable pitch or staggered edge, supply `passageFraction` on each station as the fraction of a revolution since the preceding effective edge passed that same cutting section. The evaluator checks the station against its cutter envelope and the remaining stock. Geometry or contact uncertainty, rapid moves, incompatible tool descriptors and invalid inputs return a JSON error. A rejected replacement program preserves the loaded program.

A force query requires positive finite feed/RPM and 1–65,536 phases. A request can include up to 32 million station-by-phase evaluations in total. Compare results with finer edge and phase spacing to evaluate numerical convergence. The result assumes a rigid cutter at a frozen contact pose over one revolution. Physical prediction requires appropriate edge geometry and coefficients for the cutter, material, and operating conditions.
