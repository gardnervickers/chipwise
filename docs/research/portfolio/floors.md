# Finish flat faces

**Keep the operation. Collapse the pattern controls.** The strongest result is the eccentric plate pocket. One long-flute end mill wraps the island with an outside-in offset in 68.5 modeled seconds and one plunge. One-way Y rows need 144.3 s and 24 plunges. On the open relief, longitudinal zig-zag takes 13.8 s and one plunge versus 31.9 s and six for one-way. The right choice changes within a single setup. See [floor comparisons](../prismatic/finish.md) and the [alternate job](../prismatic/shop-trial.chipwise.json).

## Decisions

| Control | Recommendation | Reason |
| --- | --- | --- |
| Pattern and linking | **Remove the duplicate selector.** Offer Parallel rows with one-way or alternating travel, and Offset with inside-out or outside-in order. | Setting Zig-zag pattern and One-way linking on the keyway produced the exact 119-segment Parallel path. Parallel pattern with Zig-zag linking gave the same 60-segment relief motion as Zig-zag. The [resolver](../../../crates/chipwise-cam/src/engine/next_floor.rs) selects the explicit linking value. Preserve the two useful motions and eliminate the contradictory state. |
| Offset order | **Keep both as one option.** | Inside-out reversed the approach to the bowl, with 1,637 sampled segments and 69.2 s against 1,670 and 68.5 s. The shelf also changed. Neither order wins universally. A user can favor an entry side or protect the last wall contact. |
| Pass angle | **Keep for rows. Hide for offsets.** | Changing the outside-in bowl to 41° reproduced every decoded segment. The shelf did the same at 58°. With parallel rows the keyway took 115.6 s across, 88.0 s diagonally and 41.0 s along. Preserve edge picks and numeric angles. |
| Cut direction | **Keep for loops and one-way rows.** On alternating rows label the first cut and cleanup direction if that is what changes. | Reversing all four floor directions changed all four motion sequences. Alternating rows necessarily traverse both ways. |
| Boundary cleanup | **Rewrite.** Distinguish a perimeter cut from run-past distance and expose its order. | [The pattern implementation](../../../crates/chipwise-ops-prismatic/src/floor.rs) uses cleanup to choose open-edge run-out before filling. A one-way raster with cleanup last overwrote the selected axis on 58.7% of the sampled lower floor. With cleanup off it left 17.92 mm² of the interior without a nominal-height sweep. Either choice can be intentional. |
| Stepdown limit, stepover | **Keep independent.** | Stepdown limits the skin presented to the finishing cutter. It does not rough down to a buried plane. Half-pitch passes raised the one-way bowl from 144 to 224 s without changing the last-direction percentages. The feature needs an explicit finish objective. |
| Floor and wall allowance | **Keep both.** Do not infer stock intent from the presence of a later wall. | Clearing all four floor overrides except tool selection on the saved job left 0.00 mm³ to two decimals for each of the keyway, lower wall and boss profiles, and 0.03 mm³ on the shelf. The authored 0.035 mm wall leave gave them 4.59, 8.17, 1.04 and 9.88 mm³, respectively. A deliberate spring pass remains useful. Show the preceding sweep when programming the wall. |
| Entry | **Keep Automatic and explicit Ramp.** Make the available starting distance visible. | The default keyway entry worked. Requested Ramp could not enter at X67.96 Y44.94 Z11 with stock 1.1 mm above tip. This deliberate refusal is preferable to substituting a plunge under the same label. The inside trial is partial. |
| Lead-in, different lead-out and overlap | **Keep editable line, perpendicular, radius, sweep and vertical components where they fit. Hide closed-loop overlap on open rows.** | The [floor adapter](../../../crates/chipwise-cam/src/engine/next_floor.rs) offers authored leads ahead of ordinary entries and can use another approach when they do not fit. Apply the per-pass readback proposed in [shared controls](shared.md). The exact floor lead combinations were not swept. |
| Stay down | **Keep only where transfers permit it.** | A zero cap did not change a one-way open relief that already retracts. Show the controlling retract policy. This comparison alone does not imply that the distance control fails elsewhere. |
| Ra | **Relabel as a modeled feed limit and show when it binds.** | 0.4 µm on the keyway, 1.6 on the bowl, 0.2 on the shelf and 0.1 on the relief all retained the original feeds and motion. A deliberate 0.01 µm model stress test reduced 826.7 to 734.8 mm/min on the keyway and 1860.1 to 1350 elsewhere with identical geometry. This is not a machining recommendation. The field does work. The [editor](../prismatic/iteration.md) did not explain the controlling constraint. |
| Cut over holes | **Keep as a size threshold for crossing voids.** | A cutter traversing a small opening can maintain a row. It must still respect raised islands and stock. See [geometry](../../../crates/chipwise-ops-prismatic/src/floor/geometry.rs). No threshold sweep in this audit. |
| Selected faces, containment, clearance and height band | **Keep, separate face selection from travel height.** | Height selects floor levels. An open edge can benefit from deliberate run-out. The [browser exercise](../prismatic/authoring.md) showed why face visibility and tool reach matter. |

## Reproduce the option comparisons

Use the [study driver](../prismatic/README.md#reproduce) with the unchanged STEP, the original recipe in an output directory called `original`, and the [zig-zag control](../prismatic/finish_study.py) in `zigzag`. This script writes only the six additional recipe files in the requested directory. The last invocation also prints the comparisons.

```sh
p=docs/research/portfolio
study=docs/research/prismatic
out=$(mktemp -d)
python3 "$p/floor_options.py" "$out"
python3 "$study/finish_study.py" generate "$out"
cp "$study/recipe.json" "$out/original.json"
for c in original zigzag aliases inside rate tight reverse defaults; do
  CW_PLATE_EXPORT=1 RAYON_NUM_THREADS=2 cargo run --profile quick --locked \
    -p chipwise --example plate_plan -- "$study/plate.step" "$out/$c.json" "$out/$c" || {
    test "$c" = inside && test -f "$out/$c/summary.json" || exit 1
  }
done
python3 "$p/floor_options.py" "$out"
```

[Option driver](floor_options.py). Hashes cover ordered move type, tool and sampled XYZ endpoints per operation, excluding time and source line. Each case changes settings on multiple floors. They share incoming stock, so downstream timing differences cannot be attributed to a single knob. The default case intentionally removes all floor overrides except tool choice. No release policy depends on any study metric.
