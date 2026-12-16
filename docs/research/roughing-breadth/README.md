# Roughing across connected features

16 December 2026 · Fusion 2707.1.23 on macOS · Chipwise research drivers from a working tree based on 3b4ebca22. These observations are specific to the captured settings. No machine trials.

[Expanded Fusion study](extended.md) covers entry, turning room and transfers on 240 additional planar cases.

## What changed when we joined the features?

We opened a fork into a chamber with an off-center island. Each connected case is one 2D Adaptive operation on one floor. The five enclosed versions all visit chamber → fork → chamber in Fusion, even on reflection and with the island removed. Opening the fork to outside stock reverses the sequence. In five of six runs the first crossing includes a floor-level link and the return includes a lift. At 10 mm with the island, both crossings include lifts. The reflected 10 mm run preserves coverage despite changing transfer behavior.

[Core visits and residuals](zones.csv) use a full cutter diameter of separation between the two measurement boundaries and the ends of the 16 mm throat combined. The fork core ends at X35, the chamber starts at X57, and the join includes the intervening strip. Reflection reverses X. F and C denote visits by cut points, collapsing consecutive repeats. The transfer spans the last cut point in one core to the first in the other. A reentry includes any excursion above the floor, rapid or entry in that span, even when that event occurs inside the join. The label describes the whole interval. It does not locate a retract at the seam. The Fusion classification uses raw cutting labels, excluding leads. Buffered cutter sweeps on the floor independently estimate reachable area left in each region.

| Test | Previous fork | Continuous fork | Fusion fork | Previous join | Continuous join | Fusion join |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Isolated fork | 8.21% | 0.41% | 0.63% | — | — | — |
| 8.2 mm throat | 8.20% | 0.41% | 0.63% | 22.57% | 0.63% | 0.90% |
| 10 mm | 8.19% | 0.40% | 0.63% | 0.54% | 0.54% | 0.77% |
| 11.8 mm | 8.16% | 0.40% | 0.63% | 0.54% | 0.53% | 0.68% |
| Open fork, 10 mm | 8.72% | 0.33% | 0.45% | 0.57% | 0.57% | 0.77% |

[Previous zone measurements](initial-zones.csv) showed the fork loss even in isolation. Both fork and throat suffered from the same rule. Continuous applied Wavefront's short-pass cutoff to all guide points. Removing it everywhere made a partially cleared room suppress a second entry through a neck the cutter could not clear. Continuous now labels entry components using the minimum round orbit diameter, then generates cutting guides with only the caller's explicit width restriction. Exact wall checks, entry feasibility and the per-chord load bound still apply. The room labels are a geometric heuristic. These traces cannot establish whether Fusion switches algorithms internally.

## Breadth and tradeoffs

[All 105 results](scores.csv) and [the original run](initial-scores.csv) include empty outcomes. The common set of 33 floors excludes slots 6.2 and 8 mm. Fusion generated neither. Continuous now clears the 8 mm slot with 0.76% remaining, but only 6% of its loaded travel occurs in continuous runs at least one tool diameter long. The cut is fragmented.

| On the 33 common floors | Previous Continuous | Continuous | Fusion |
| --- | ---: | ---: | ---: |
| Median reachable area remaining | 0.485% | 0.354% | 0.514% |
| Cases above 2% | 11 | 1 | 3 |
| Sum of modeled seconds | 6,639 | 6,945 | 6,755 |
| Turns over 90° between cut or link chords | 2 | 0 | 14 |
| Lift motions | 58 | 48 | 36 |
| Highest sampled cutting engagement | 48.4° | 49.5° | 55.5° |
| Median share of loaded travel in long runs | 86.4% | 85.9% | 90.7% |

The 2% threshold is descriptive. Six related galleries give branching extra weight. Across the 33 paired cases 15 improved coverage and 18 stayed unchanged at the reported precision. The new paths took 4.6% longer in aggregate than the old paths and 2.8% longer than Fusion. No new link touched stock in the sampled replay. A 0.022 mm stretch of opposite-side exposure remains on gallery82. The [run metric](../fronts/runs.rs) breaks on sharp changes or appreciable air. It is sensitive to short cuts and does not imply a surface finish.

On gallery100 Continuous took 524 modeled seconds and left 7.72 mm². Fusion took 512 and left 11.36. Wavefront took 490 and left 23.75, with 71 turns over 90° and 118.5° peak engagement versus zero and 48° for Continuous. On neck64 both methods and Fusion left part of the thin connector. Continuous left 4.65% and Fusion 5.61%.

### Independent room-access challenge

[42 more sections](necks.csv) use two unequal rooms with an offset connector and three paired radius and rotation settings. All reached both remote ends. The nine narrowest cases, with free centre width from 0.1R through 0.3R, used two entries and left 5.4–5.9% of stock. These are kernel grid estimates. They are separate from the independent rim replay above. Reaching both rooms does not imply full connector coverage.

## Decision and native jobs

Adaptive Roughing now uses Continuous exclusively. The Wavefront rows below are historical controls. Reproduce the three-way comparisons at `a80ea7481`. The new paths substantially reduce broad areas of missed stock. Their weak spots are long narrow channels, short runs and additional travel. The results do not justify automatic switching.

Repeated the two [native jobs](../continuous-eval/README.md) with the new planner. Times below apply the same transfer clock to the complete published roughing motion including Z. The bracket uses fallback XYZ dynamics. The two return plate paths are essentially tied. The bracket costs Continuous another 155 seconds. All four jobs planned and were eligible for export, with skipped-feature warnings. The Continuous bracket still reported 0.095 mm² summed across levels with no certified arrival. The comparison covers software planning only.

| Job | Method | Roughing seconds | Cut chords | Retracts |
| --- | --- | ---: | ---: | ---: |
| Return plate | Wavefront | 2627.65 | 45,502 | 3 |
| Return plate | Continuous | 2627.25 | 142,338 | 5 |
| Bracket | Wavefront | 3471.35 | 17,234 | 33 |
| Bracket | Continuous | 3626.16 | 47,245 | 52 |

## Fusion whole parts

[Cut runs in time order](visits.csv) cover eight single 3D Adaptive operations and one paired retry. Each row starts at a new cutting run or change in Z rounded to 0.001 mm. The distance via intervening non-cut moves includes leads. Level changes take priority over other labels. Same-level transfers count as reentry for a rapid, movement 6 or rise over 0.01 mm. Other same-level transfers count as down. The manifold had 1,015 down and 12 reentries over eight cutting levels. These counts include short internal links. They do not identify semantic features or prove actual cutter contact.

The return plate initially received top and perimeter cuts with no warning. No cutting segment below Z16 crossed the interior window X4–128, Y4–84. Duplicating the setup and changing helicalRampDiameter and minimumRampDiameter from 5.7 / 3 to 2.5 / 1 mm brought cutting motion into the channel. Both records remain in the corpus. This is an entry sensitivity test. The smaller helix is not a recommended recipe. Whole-part paths have no matched Chipwise score here.

## Capture and replay

The [cases](cases.json), [tool](tool.json), [Fusion helpers](fixture.py), [trace post](trace.cps) and [archive](fusion/) preserve the experiment. The 35 floors are 2 mm deep in 7 mm stock. Each uses a 6 mm flat end mill, 0.9 mm optimal load, climb, zero lift height, maximum stay-down setting, 0.01 mm tolerance and no stock allowance. The eight STEP models use 2 mm side and 1 mm top and bottom offsets. The operation spans 15 mm from stock top with 3 mm maximum and 0.6 mm fine stepdowns, 0.3 mm radial and axial allowance and 0.02 mm tolerance. This bounds the study to upper features. Tool feeds were 600 cutting, 1,200 linking and 150 ramp in mm/min at 12,000 rpm.

To recapture, use a disposable Fusion design. For each case call fixture then operation with the tool JSON string. Import each STEP separately into a fresh design and call multi with its occurrence. Activate Manufacture, generate each operation, await completion, then call record with a scratch folder ending in a slash containing trace.cps. Use unique setup names matching the cases, multi- plus the STEP stem, or retry- plus the stem. Place matching STEP files beside the exports and run archive.py on that folder in a separate checkout to compare against this capture. The JSON records enabled readable scalar/choice parameters in API units, including cm for lengths, and native machining estimates. CSV hashes cover uncompressed bytes. CSV XYZ are mm, arc chord tolerance 0.002 mm. The post emits research traces only.

Run from the repository root in the development shell. Only the first command after setup is needed to check the frozen data. Current drivers compare Continuous and Fusion and write summaries in the scratch directory.

```sh
x=docs/research/roughing-breadth
t=$(mktemp -d)
run_breadth_python() { uv run --no-project --with shapely==2.2.0 python "$@" ; }
run_breadth_python "$x/test_archive.py"
python3 docs/research/roughing-comparison/build.py "$t"
python3 docs/research/fronts/build.py "$t"
run_breadth_python "$x/bench.py" "$t" 2
run_breadth_python "$x/transitions.py" "$t"
run_breadth_python "$x/necks.py" "$t" > "$t/necks.csv"
python3 "$x/view.py" "$t" "$t/breadth.html"
run_breadth_python "$x/levels.py" "$t/levels.html"
```

The planar driver offsets protected walls by the cutter radius and intersects the swept legal domain with the target. Open edges allow adjacent air. The grid replay uses 0.025 mm spacing and 480 angular samples. At Z−2, Fusion movements 1/2/3 count as floor cuts, 5 as links and 6 as entry. Off-level excursions become straight XY transfers between floor endpoints. The shared XYZ clock uses 600 mm/min for cutting and flat entry, 1,200 for links and machine rapid for lifted XY. It omits vertical travel, descending helix time and production relinking. Chord error, discretized circles and sampling limit precision. The views are illustrative. Neither coverage nor a valid path establishes physical acceptance.
