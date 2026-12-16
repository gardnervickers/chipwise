# Cut endpoints and return curves

Follow-up to [retiring removal fronts](../fronts/README.md). Can the planner turn earlier by trimming unloaded ends of cuts? Can it return smoothly through previously cleared material? Use the same 13 synthetic levels and the first level of Return. These are development inputs. [Results](results.csv) include every case and the rejected variants.

## Decision

Keep fixed cutting strokes and investigate a choice of stock-cleared return curves. Drop sampled endpoint trimming for now. The moving-end trial only saved 4.23 s out of 2,201 s across the synthetic levels compared with the same curve policy at fixed endpoints. On the clipped pocket it missed an extra 0.0004 mm² sample. A coarse air reading cannot establish that skipping a segment preserves stock history.

| Method | Synthetic seconds | Turns >90° | Link exposure mm | Return seconds | Return turns >90° | Return link exposure mm |
|---|---:|---:|---:|---:|---:|---:|
| Continuous | 2,019 | 0 | 0 | 901 | 0 | 0 |
| Exact pruning | 2,133 | 2,032 | 119.47 | 953 | 1,088 | 11.68 |
| Prior tangent returns | 2,251 | 852 | 119.47 | 1,088 | 15 | 11.91 |
| Fixed ends | 2,201 | 852 | 37.38 | 1,026 | 15 | 8.24 |
| Moving ends | 2,197 | 850 | 37.42 | 1,025 | 5 | 8.43 |
| Screened fixed ends | 2,202 | 856 | 0 | 1,021 | 19 | 0 |

Screened returns added 3.2% modeled time over exact pruning on synthetic inputs while reducing sharp turns by 58%. Near reversals over 150° only fell from 57 to 55. On Return, 101 links moved at least one endpoint in the moving-end trial, saving 0.31 s. There was little freedom to trim. Only one of 1,104 strokes began with an unloaded chord, and 114 ended with one. Screened returns added 7.2% over exact pruning. They kept all the cuts and left 1.04 mm² versus 10.27 for Continuous. Continuous used two lifts here and 28 on the synthetic inputs. The field used none. The model omits vertical motion.

The screened field still trails Continuous on aggregate time and sharp turns. The strongest example is the ellipse, where it took 173.15 s versus 182.02 for Continuous, with zero sharp turns for both and 0.13 versus 1.71 mm² left. The serpentine still took 249.91 versus 178.14 s and had 131 sharp turns. Screening improved travel clearance but has no effect on cut engagement limits. For example the offset lobes still have a 1.317 mm measured peak projected width with a 0.75 mm request.

## Method

* Begin with the exact-pruned field. [Trace](contact.py) chord contact using the previous chronological replay at 240 leading-rim bins and up to 0.06 mm spacing. The moving variant can trim whole unloaded chords up to one radius and at most half the current stroke per end. Keep one contact history for proposals and independently replay the resulting sequence.
* [Plan](plan.py) sharp joins using tangent arcs and a common straight at radii 0.125R, 0.25R and 0.5R. Minimize link distance less twice the trimmed length (link feed is twice cut feed), plus a curvature penalty proportional to arc sample count divided by relative radius. Keep the 1.5R detour limit and test emitted centerlines against the domain. For shallow multi-chord joins, try a small leftward offset tapering to zero at the ends. The fixed variant disables trimming. These choices are heuristics.
* [Screen](guard.py) the fixed variant in chronological order. A leading rim sample outside every earlier swept capsule rejects that link. This conservative choice also charges space outside initial stock. Use 720 bins and 0.02 mm spacing. Try the previous large-radius tangent, then project the original route into center regions inset by 0.015R, 0.05R and 0.12R, then try the original path. Preserve endpoints and refuse unresolved routes. Multiple alternatives can be tested against the same history because only the pilot and unchanged cuts advance stock. This independence would break if travel were allowed to cut. Five levels required substitutions.
* Recheck with 915 bins at 0.018 mm spacing. No sampled exposure on any screened path. The [comparison replay](../roughing-comparison/README.md#measurement) at 576 bins and 0.0225 mm spacing independently measured zero link contact, zero touched stock cells, no gaps, no center overruns and no newly missed cells on screened paths. Both use the same underlying swept geometry. Finite sampling can miss grazing and provides no continuous clearance proof. The screens do not cover holders, fixtures or vertical motion.
* Modeled time and sharp turns are proxies. The turns in this study occur in travel or transitions. None of the measured turns above 90° had both adjacent ends loaded. A controller can blend or slow differently. These results do not establish physical finish, production planning latency or machining safety.

## Reproduction

First follow the [fronts reproduction](../fronts/README.md#reproduction) in the same environment and retain the temporary directory and positional case names. Use the same Python environment with Shapely 2.2.0. The first screen invocation builds the probe. The second performs the additional sampling check.

```sh
j=docs/research/joint-returns
python "$j/test_joint.py"
python "$j/contact.py" "$t" "$@"
python "$j/plan.py" "$t" "$@"
python "$j/screen.py" "$t"
python "$j/guard.py" "$t" "$@"
python "$j/screen.py" "$t" "$@"
python docs/research/fronts/measure.py "$t" 2 margin,continuous,exact,smooth,fixed,joint,guard "$@" > "$t/joint.csv"
```

Compare by case and method, excluding the margin reference. The archived controls came from the previous study. Byte-identical fixed and screened paths reuse measurements. New area uses the margin reference in both studies.
