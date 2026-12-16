# When to retire a removal front

Follow-up to [the field and cycles comparison](../roughing-comparison/README.md). This isolates three decisions after the original field emits cut fragments. When is a branch done? Which fragment comes next? How should we return to it?

## Findings

The field keeps advancing around the whole perimeter while individual branches approach fixed points. A corner can keep emitting exactly the same short stroke while another branch progresses. The scheduler then repeatedly visits those corners. This explains much of the apparent cost of crossing between lobes.

[Measurements](results.csv) sum the ten original synthetic cases and three new cases (offset lobes, a T junction and a staircase). This is an intentionally challenging sample. The totals weight long cases heavily and include paths with measured link contact. They describe the experiments, including failures.

| Schedule | XYZ seconds | Cut strokes | Turns over 90° | Over 150° | Lifts | Residue mm² |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Field with inset links | 2,633 | 3,668 | 4,055 | 896 | 0 | 13.68 |
| Retire exact repeats | 2,133 | 1,966 | 2,032 | 57 | 0 | 13.68 |
| Exact plus tangent returns | 2,251 | 1,966 | 852 | 55 | 0 | 13.68 |
| Continuous | 2,019 | 1,417 | 0 | 0 | 28 | 37.61 |

**Keep exact retirement for further research.** For a fixed planar tool, a segment traversed in either direction sweeps the same set. Drop a complete stroke only when every nonzero segment already occurred in retained cutting strokes at emitted precision. This also catches subsets and reversed sequences. The proof assumes a single unchanged tool, plane, orientation and monotonically decreasing stock. It concerns removal alone. It does not justify dropping deliberate repeat passes in authored jobs, changing the planner's internal front evolution, or assuming new travel is clear. Reconnect in original order using the field router, then independently replay. All 14 levels retained the same remaining cells, peak angle and projected width at the measured resolution. The original grazing on swell, serpentine, compound and Return persists.

**Reject proximity as a retirement rule.** The merge trial groups equally sampled strokes whose corresponding vertices are within R/100, keeping the last. The neck fell from 318 to 212 s with exact pruning and to 194 s with merging. Yet peak contact went from 45.625° to 59.062° and projected width from 0.963 to 1.458 mm. The same failure occurred on the T (46.875° to 56.562°). Final coverage hid the missing intermediate relief. The order trial reruns the original dependency scheduler after merging. Its biggest saving over merging was about 3 s on the offset lobes. This result only tests this particular nearest-ready policy.

**Tangent returns can earn their cost.** Between cuts with a turn above 60°, try common tangents between oriented endpoint circles. Test radii R/2, R/4 and R/8 in order. Take the shortest contained candidate at the first usable radius with at most 1.5R added length, otherwise retain the original link. On the ellipse this removed all 91 sharp turns at 171.2 → 177.9 s, still below Continuous at 182.0 s. On the clipped pocket exact pruning plus blending left 4 of 74 turns and took 155.4 vs 153.6 s originally. Some returns cannot curve inside the boundary with fixed endpoints. Smooth links can also graze material. The experiment checks domain containment before replay and has no stock-clearance guarantee.

**Return plate, first level only.** Exact pruning removed nothing. Tangencies reduced 1,088 sharp turns to 15 but increased modeled time from 953 to 1,088 s and increased link exposure from 11.68 to 11.91 mm. Continuous took 901 s. Any general replacement still needs to address long cross-channel travel and stock-aware linking. Explore moving the departure and arrival points along already cleared portions of cuts, using the shared clearance checks before accepting any return.

## Measurement

The [same timing and replay assumptions](../roughing-comparison/README.md#measurement) apply. Use 576 leading-rim bins, 0.0225 mm maximum spacing and 0.02 mm stock pitch. Counts over 90° and 150° use adjacent XY chords at least 0.001 mm long, include transitions to and from links and reset at lifts and entry. Continuous's lift cost is understated since vertical time is excluded. No method showed sharp turns with both adjacent ends loaded on these synthetic levels. Large counts primarily describe transitions and empty moves. A sharp turn differs from a large total heading change through a smooth arc. Neither count predicts physical acceleration or finish.

The instrumented replay measures the fraction of engaged travel in runs at least one diameter long. End a run on a lift, a turn over 60° or an unloaded interval longer than 0.05R. Only engaged travel contributes length. This is a heuristic for comparing like shapes. A short intentional cut can still be excellent. Long-run fraction on the neck stayed at 90.2% across the baseline, exact pruning and tangent links. Avoid interpreting reduced air travel as longer continuous cutting.

## Reproduction

Start with the disposable tools and levels from [the comparison](../roughing-comparison/README.md#reproduction). Use the same Python environment with Shapely 2.2.0. The following commands assume the original Continuous paths in $t/out. The extra measurements use a temporary instrumented replay. No application or production planner changes are required.

```sh
f=docs/research/fronts
python "$f/build.py" "$t"
mkdir -p "$t/branches"
cp "$t"/out/*.continuous.json "$t/branches/"
python "$f/holdouts.py" "$t"
python "$f/fronts.py" "$t/branches" "$t"/levels/*.txt
set -- neck elbow wedge bevel short oblique oval swell serpentine compound tee stairs offset return
python "$f/blend.py" "$t" "$@"
python "$f/measure.py" "$t" 2 margin,exact,merge,order,continuous,smooth "$@" > "$t/results.csv"
python "$f/test_fronts.py"
```

The archived rows were collected in batches. Compare by case and method. The code regenerates full-precision endpoint information for the router while identifying repeats at four decimals. The Python study measures modeled path time. Its own compute cost includes expensive repeated routing on dense curved boundaries.
