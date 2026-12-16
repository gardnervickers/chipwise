# How much can cut ordering save?

Start with the [screened returns](../joint-returns/README.md) on the same 13 synthetic levels and the first level of Return. These are development cases. The cutter, planar stock, entry and directed strokes stay fixed for the order experiment. A separate diagnostic allows reversing strokes. All results are offline.

## Decision

Keep the original order. On Return, changing the order of independent groups saved 0.46 s. Across the synthetic levels it saved 2.61 s in 2,202 s, with two additional turns above 150°. Neither mixed-direction trial maintained contact limits. A useful future experiment would generate strokes for the actual approach direction and evaluate engagement as the cut advances. Reversing a stroke preserves its swept set while changing the stock the cutter encounters along it.

### Return, first level

| Method | Modeled seconds | Link mm | Turns >90° | Turns >150° | Peak cut exposure | Link exposure mm |
|---|---:|---:|---:|---:|---:|---:|
| Screened returns | 1021.42 | 5054 | 19 | 0 | 45.63° | 0 |
| Reordered groups | 1020.96 | 5049 | 19 | 0 | 45.63° | 0 |
| Mixed, distance only | 784.24 | 1094 | 1087 | 970 | 99.06° | 1.46 |
| Mixed, turn penalty | 1014.23 | 4935 | 36 | 18 | 98.44° | 0 |

The shortest mixed path reversed 585 of 1,104 strokes. Its peak projected width rose from 0.972 to 3.504 mm at a 0.9 mm request. The turn penalty reversed only 31 but still reached 3.440 mm. Both left the same sampled final stock. The constricted pocket showed the same failure with peak exposure rising from 45.63° to 99.38° and 94.06° respectively. The baseline itself sometimes exceeds nominal width.

## Distance bound

The straight chords between successive directed strokes on Return sum to 3,864.33 mm. Even ignoring dependencies, the minimum assignment costs 3,752.56 mm. Thus at most 2.90% of **straight connection distance** can be saved by reordering those directed strokes with the first cut fixed. Preserving the order of overlapping sweeps raises this floor to 3,842.92 mm. The 64-state beam found 3,857.38 mm. The screened path uses 5,054.27 mm because links bend around stock and smooth transitions. The bound does not limit potential savings from changing link geometry, moving stroke endpoints, or changing the cuts themselves.

[Assignment](bound.py) connects each stroke end to exactly one other start or a free finish. Each start except the first has one predecessor. Every complete tour induces such an assignment. The relaxation allows disconnected cycles, which can only lower the optimum. Under precedence constraints a stroke with successors cannot finish, an ordered pair cannot run backwards, and no pair can be adjacent if a third stroke must intervene. These exclusions preserve every feasible tour. Distances ignore containment, curvature, acceleration and material. [Bounds](bounds.csv) include a relaxed order with only the first cut pinned. The beam keeps the original order if the search costs more and reports how often it discarded states. Neither output is itself a routed toolpath.

## Experiments

* [Precedence](order.py) preserves the order of any pair of polylines within twice the cutter radius plus 0.0002 mm. For a fixed planar circular footprint, wider separation means the two cuts remove disjoint material. This sufficient rule may exclude harmless reorderings. Returns require a separate check because stock at the time of a link can change.
* [Group exchange](blocks.py) swaps adjacent runs when all cross-run cuts commute, preserving the first and last strokes. It scores the three changed connections, then uses weighted interval scheduling to choose exchanges with disjoint affected links. The objective is length plus one radius times the sum of positive differences between 0.5 and the cosine of each heading change. Exchanges with exposed links at 720 rim bins and 0.02 mm spacing are discarded. The original union of sweeps is restored at each completed exchange. On the neck, raw straight-chord search suggested 826.50 → 670.91 mm, but the routed group trial saved only 0.81 s. The group trial explores a smaller neighborhood than the beam.
* [Mixed direction](transitions.py) keeps stroke order and chooses forward or reverse by a two-state dynamic program. It prices the original screened returns and new direct, inset and tangent alternatives. The initial orbit and first stroke remain fixed. Both orientations expose the same swept set to later links, so candidate links can be sampled against the original prefix. The cheap screen at 360 bins and 0.04 mm missed contact caught by the independent finer replay. Mixed direction is diagnostic only. Opposite-side exposure is expected on reversed cuts.
* [Measurements](results.csv) use the [previous replay settings](../roughing-comparison/README.md#measurement), including 576 bins and 0.0225 mm sampling. Reordered groups preserved sampled remaining cells, peak engagement and zero detected link contact. Timing excludes vertical travel, native relinking and controller behavior. Sharp transitions are measured on XY chords, including air moves. These comparisons do not establish machine safety, finish or actual cycle time.

## Reproduction

Follow the [joint returns instructions](../joint-returns/README.md#reproduction) first. Retain the case names in the shell positional arguments and the temporary tools directory. Use Python with Shapely 2.2.0 and SciPy 1.18.1.

```sh
x=docs/research/crossings
python "$x/test_crossings.py"
python "$x/order.py" "$t" "$@"
python "$x/bound.py" "$t" "$@" > "$t/bounds.csv"
python "$x/blocks.py" "$t" "$@"
python "$x/transitions.py" "$t" "$@"
python docs/research/fronts/measure.py "$t" 2 margin,continuous,guard,blocks,shortest,gentle "$@" > "$t/crossings.csv"
```

Compare by case and method, excluding the margin reference. The archived table reuses the prior controls and byte-identical unchanged paths. The columns shortest and gentle in the method field designate the two mixed trials.
