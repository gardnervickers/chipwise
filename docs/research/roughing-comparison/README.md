# Comparing roughing cycles and removal fields

Reproduce the Wavefront comparison at `a80ea7481`. The current driver only supports Continuous.

Two independent research drivers compete with the existing Wavefront and Continuous level planners. The objective is less modeled elapsed time for comparable useful removal. The local experiment receives channel rails. The field experiment gets a closed center region and stock. Neither driver runs in the workbench.

## Decision

Keep Continuous as the comparison point. Neither approach achieved a repeatable 15% saving on its intended class. The most promising follow-up is to isolate how the field schedules arcs in broad pockets. It achieved two time and coverage wins without detected link contact there. Evaluate it on more shapes before committing to integration.

[Nominal paths](nominal.csv) use the same requested width on every method for a given input. In this table, A uses fitted ends on Return. B uses the guarded links (`margin`). Times are modeled seconds. Parentheses give sampled stock left in mm². A dash means no input rails were supplied.

| Level | Continuous | A · cycles | B · field |
| --- | ---: | ---: | ---: |
| Clipped pocket | 164.1 (2.23) | — | 153.6 (0.65) |
| Rotated ellipse | 182.0 (1.71) | — | 171.2 (0.13) |
| Constricted pocket | 200.7 (4.35) | — | 317.8 (1.67) |
| Serpentine channel | 178.1 (3.39) | 181.6 (0.46) | 329.1 (1.00)† |
| Return first level | 901.4 (10.27) | 896.9 (10.66) | 953.3 (1.04)† |

† Travel touched stock in fine replay. Wavefront is included in the CSV. It frequently ran faster with substantially higher contact and opposite-side engagement. The comparison here uses Continuous because it more closely matches the contact objective.

### A · [Locally optimized cycles](../optimized-cycles/README.md)

The development slot's middle half improved 14.92% against Continuous. The full slot improved 10.73%. All five blind channels were slower. The cycles eliminated lifts where present and left less stock on all five. On the serpentine, cutting through air fell from 236 to 32 mm while link length rose from 538 to 823 mm. Counting only engagement would reward the slower path.

On Return, the first attempt followed ideal end caps and ran 8.36 mm of path outside the supplied polygon, reaching 0.0087 mm beyond it. Fitting to the actual edges removed that excursion. At 128 segments per quadrant the vector check found 0.554 mm² newly missed and 0.148 mm² newly cleared relative to Continuous. The fitted time saving was only 0.5%. At the job's faster link and slower ramp rates, the same paths modeled 888.0 vs 894.1 seconds.

[Width sensitivity](wider.csv) changes every method's width to R × (1 − cos 55°). A won two of the five blind channels. Fitted Return took 627.6 vs 663.0 seconds. The larger change from 901.4 to 663.0 seconds occurred within Continuous itself. This experiment gives no basis for increasing the user's engagement setting automatically.

### B · [Removal field](../removal-field/README.md)

The plain march (`field`) won on the ellipse. On the clipped pocket it grazed stock during links. The guarded version won both by about 6%, with 45.625° peak sampled cutting exposure. The vector cross-check found no newly missed area at five decimals in either case, and an extra 1.54 and 1.60 mm² removed respectively. In the ellipse, unloaded cutting fell from 119 to 4 mm with only 16 mm more linking. In the constricted pocket, links grew from 543 to over 2,100 mm. Joining distant pieces of a front can dominate the cost even when all the moves stay down.

[Precision trials](precision.csv) retained full coordinates (`fieldprecise`). This removed the clipped pocket's contact, but both variable-direction channels still showed contact. The guarded links likewise need further work on bends. Long lengths of rim exposure can correspond to a very thin sliver of material. Both measurements are reported.

A separate [boundary experiment](precision.py) simplified the center domain at R/300 and inset it by 1.1 times that tolerance, requiring containment. The original geometry still governed scoring. One paired in-process run reduced the compound channel from 948 vertices to 106 and 18.89 s to 0.20 s of generation, with 0.89 → 2.23 mm² left. The serpentine went from 924 to 118 vertices and 11.21 to 0.23 s, with 1.00 → 3.07 mm² left. Both still lost on machining time. This shows sensitivity to tessellation and the cost of sacrificing boundary fidelity. These Python measurements are single observations.

### Does whole-pocket optimization pay?

The development study tried 336 proposals. A second, independent [search](search.csv) tried another 336 on five blind pockets and two straight channels. It included 12 start choices per case and six spatial modes at three amplitudes around each of two starts. The geometric search produced 324 timed paths. The solver screened them in time order until the first passing path in each group, using its own coarser replay. Blank screening fields indicate untested candidates. The nominal CSV rechecks all 14 alternative start and spatial winners at fine resolution. Even the unchanged start failed the width screen on the wedge. The comparison there includes it only as a diagnostic.

The best spatial result in the neck took 305.8 s, improving on 314.3 for the alternate start and 317.8 for the guarded original. Continuous took 200.7. On the clipped pocket the fit saved 0.26 s relative to the guarded march, leaving an additional 0.107 mm² in fine replay. On the ellipse, shifting the start saved 0.26 s and the spatial fit lost 0.34 s. Search took 1.6–11.6 s per input in this Python run. We excluded dense bends and Return from the spatial search because even a single march took seconds. These results constrain the tested family of spatial delays. They leave open what a different order of connecting the arcs could do.

### Nominal width and measured width

These are matched settings, with no guarantee of an exact maximum width. The guarded ellipse and clipped pocket each reached 0.901945 mm against 0.9 mm when replayed with 2,304 angular bins and 0.01125 mm travel spacing. Continuous reached 0.952 and 1.028 mm respectively on that same replay. As a [sensitivity check](reserve.csv), give the guarded planner 99% of the original width on those two cases and score against the original levels at standard fine resolution. The ellipse reached 0.890 mm in 173.4 s. The clipped pocket reached 0.913 mm in 154.8 s. A blanket margin does not reliably bound peak contact. The replay integrates exposed rim projected onto the width direction, so different exposed arcs can give different widths at the same total angle.

## How to read the trial

The ten synthetic cases were withheld from both researchers. The original methods were frozen first, then each revision was tested separately. The [return plate](../../../cam/acceptance/trials/parts/briefs/return-plate.md) is a known development problem. Keep it separate from the blind results.

* The channel set includes a rotated straight, changing width, two opposite bends, a rotated variable-width bend with a different cutter, and a short channel where entry and cleanup carry more weight. The cycle method gets two ordered rails. The measurement omits their extraction cost.
* The other set contains an asymmetric clipped pocket, rotated ellipse, tapered quadrilateral, L and two lobes with a constriction. These challenge corner closure, asymmetry, splitting and travel. No channel decomposition is supplied here.
* Each synthetic case starts solid. The material ring is the permitted center polygon offset outward by the cutter radius. A 6 mm cutter gets 0.9 mm nominal width and a 5 mm cutter gets 0.75 mm. The controls receive the corresponding native link clearance, minimum clear width and narrow-slot threshold.
* [Return input](return-level.txt) is the first level at setup Z −3.922 from the six-operation job in the [native comparison](../continuous-eval/README.md). For this trial, discard the disconnected external region with no stock and pass the identical remaining polygons to all methods. Restricting the domain changes the control's grid origin. Numbers from this comparison cannot be substituted into the original full job. The rails come from intersecting normals along the CAD centerline with that region.

## Measurement

[Timing](timing.rs) calls the native XYZ transfer clock with the actual ordered chords. The primary rates are 600 mm/min cutting and orbit, 1,200 mm/min linking. The second configuration uses the return job's 12,000 mm/min linking and 150 mm/min ramp feed. The feed sum omits acceleration. Each lift splits continuous motion and contributes only its XY rapid. The comparison includes end treatment, a planar entry and internal links. It excludes vertical motion, approach, controller readback, native relinking, machine verification and cutting load. More lifts make the modeled saving optimistic.

[Replay](../continuous-eval/replay.rs) measures fresh rim exposure chronologically, separately for cutting, orbit and travel. Peak and p99 here cover level cuts. The fine run uses 576 bins, up to 0.0225 mm between samples and 0.02 mm coverage pitch. Check area left and where it moved. A low net change can conceal newly missed stock. The independent vector check subtracts the union of round stroke buffers from the material. Both measurements approximate the geometry.

[Scoring](score.py) measures center travel outside the domain along entire segments and estimates the maximum excursion with polygon offsets. A 0.000072 mm margin allows the four-decimal driver coordinates to round onto a boundary. Breaks, link contact, wrong-side exposure and departures require inspection before crediting a time win. The raw CSV status records whether measurement succeeded. It does not certify any path.

## Reproduction

From the repository root inside the development shell with the project dependencies available, use Python with Shapely 2.2.0. The following commands use a disposable output directory.

```sh
d=docs/research/roughing-comparison
t=$(mktemp -d)
python3 "$d/build.py" "$t"
uv run --no-project --with shapely==2.2.0 python "$d/test_score.py"
uv run --no-project --with shapely==2.2.0 python "$d/cases.py" "$t/levels"
uv run --no-project --with shapely==2.2.0 python "$d/return_plate.py" \
    "$d/return-level.txt" "$t/levels/return.txt"
uv run --no-project --with shapely==2.2.0 python "$d/score.py" \
    "$t" "$t/out" "$t"/levels/*.txt > "$t/controls.csv"
```

Repeat an invocation with `--saved --refine 2` to double replay density on the saved paths. Retain the original method arguments. The script reports missing and refused cases and exits nonzero on unmeasured rows. Wall time includes process startup and serialization. Cross-language single-run times measure prototype cost and do not predict native planning latency.

Use these method arguments on the corresponding levels with the same scoring command. For example, run the ellipse with the guarded and fitted fields as follows.

```sh
a=docs/research/optimized-cycles
b=docs/research/removal-field
uv run --no-project --with shapely==2.2.0 python "$d/score.py" \
    "$t" "$t/out" "$t/levels/oval.txt" --refine 2 \
    --method "margin=python3 $b/variants.py --margin {level}" \
    --method "fit=python3 $b/search.py --tools $t {level}"
```

| CSV name | Method command | Scope |
| --- | --- | --- |
| cycles | `python3 $a/plan.py {level}` | Five channels. Add `--round` on Return. |
| checked | `python3 $a/checked.py --round {level}` | Return |
| field | `python3 $b/field.py {level}` | All |
| margin | `python3 $b/variants.py --margin {level}` | All |
| seed, fit | `python3 $b/search.py --tools $t --group seed {level}` or `--group fit` | Five pockets, oblique and short |
| fieldprecise, coarse | `python3 $d/precision.py {level}` and again with `--compress` | Full coordinates on all, simplified on five |

For the width trial, copy the channel level files including the rail sidecars and replace the second number on the first line with `radius * (1 - cos(radians(55)))`. Repeat both controls and add `--angle 55` to the cycle commands for `wide` and `checked55`. Run the precision commands inside the same Python environment as the scorer. Use `search.py --table --tools "$t"` followed by level names to inspect rejected candidates and their screening metrics.
