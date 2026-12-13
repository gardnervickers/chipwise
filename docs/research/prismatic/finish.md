# Choosing a floor pattern for the locating plate

I would keep the outside-in offsets around the boss. The path wraps the island with one plunge and follows the shape of the recess. A one-way raster stops to get to the far side of the island and starts again. It is worth that extra travel only if the direction of the final sweep matters to the user.

I would change the keyway and open relief to zig-zag for ordinary utility surfaces. The [alternate Workbench job](shop-trial.chipwise.json) makes those changes, keeps the original feature order and adds 2 mm overlap at the boss join. The [recipe](shop-trial.json) gives the intended pass settings. The trial takes 42:45 in the XYZ model, down from 43:20. My main reason for picking it is fewer interruptions in the cut. The overlap separates entry from departure at the cost of about one second of decoded motion. There is no surface measurement proving that this avoids a witness mark.

## Compare the actual passes

Each cell gives modeled seconds and the number of decoded plunge moves in that floor operation. The shelf stays unchanged. The keyway uses a 4 mm tool and 1.6 mm spacing, the other two a 6 mm tool and 2.4 mm spacing.

| Pattern | Lower bowl | Keyway | Open relief |
| --- | ---: | ---: | ---: |
| Saved plan | 68.5 / 1 | 41.0 / 4 | 31.9 / 6 |
| 0° one-way | 141.3 / 24 | 115.6 / 24 | 36.6 / 3 |
| 45° one-way | 154.9 / 28 | 88.0 / 17 | 32.3 / 3 |
| 90° one-way | 144.3 / 24 | 41.0 / 4 | 31.9 / 6 |
| 90° zig-zag | 91.2 / 9 | 23.3 / 1 | 13.8 / 1 |
| 90° one-way, half spacing | 224.0 / 44 | 51.4 / 6 | 46.6 / 10 |

These times include travel and model exact-path motion on the virtual XYZ machine. They are useful for comparing the same feature across recipes. They do not predict a particular controller's cycle time.

## A harder request

Suppose the machinist wants a single feed direction on the visible floor, including the area up against the boss. Parallel rows define the main pattern. The perimeter cleanup runs last and can overwrite the direction of those rows. With a 90° one-way sweep, 58.7% of the bowl interior received its last nominal-height footprint more than 5° from either direction along Y. Halving the spacing increased the pass count without changing this fraction.

Turning off cleanup kept the motion directional. The swept flat ends then missed 17.92 mm² of the bowl interior, 3.29 mm² in the keyway and 5.02 mm² in the relief. The later wall passes reached those areas 0.05 mm above the nominal floor on sampled rays. Half spacing reduced the missed areas to 6.05, 1.22 and 1.42 mm². All these programs posted. Users may deliberately accept those edges.

Finishing the bowl with offsets and adding a full one-way pass at the same height took another 98.7 s. That second operation removed only 0.000025 mm³ in replay. I would not add a spring pass solely to get an attractive final-pass map.

The [two-stage job](finish-skin.chipwise.json) leaves a deliberate 0.05 mm skin on three floors, then feeds one way with no perimeter cleanup. The second sweeps remove 18.35 mm³ in the bowl, 4.85 mm³ in the keyway and 4.91 mm³ in the relief. This is a practical way to give the final pass material to cut. It still leaves small strips near the perimeter. I would use this as a starting point for a directional central area. If the request includes the perimeter, I would want to finish the edge first and reserve the interior for the final rows, all within one floor operation. The 16-operation alternative takes 45:50 in the model. Compare the [skin recipe](finish-skin.json) with the [extra sweep at nominal depth](finish-last.json).

### Read the direction plots

For each sample, the plot records the direction of the last moving flat-end footprint at nominal height in the selected floor operation. It includes feed links, ignores rapids, and skips vertical and sloping moves. The grid spacing is 0.125 mm with a 0.1 mm boundary exclusion. Plus and minus along the reference use a 5° angular window. The offset bowl has no pass axis, so the plot uses X. Red means no qualifying movement there. A separate area check uses all flat-end planar movements across the job. Neither the mark a tooth leaves nor the resulting Ra is observable from this map. A return over already cleared material can change the colour without removing stock.

### Reproduce

Use the [plate driver](README.md#reproduce) for each recipe. The Python environment needs Shapely 2, Pillow and NumPy. Run from the repository root after building the driver. Keep the original STEP and operation names together.

```sh
study=docs/research/prismatic
out=$(mktemp -d)
python3 "$study/finish_study.py" generate "$out"
cp "$study/recipe.json" "$out/original.json"
set -- original across along diagonal zigzag fine no_cleanup fine_only mixed
for v in "$@"; do
  CW_PLATE_EXPORT=1 RAYON_NUM_THREADS=2 cargo run --profile quick --locked \
    -p chipwise --example plate_plan -- "$study/plate.step" "$out/$v.json" "$out/$v"
done
python3 "$study/finish_study.py" report "$out" "$@" > "$out/audit.json"
```

The output shares are percentages in the order uncovered, positive reference, negative reference, other direction. The maps folder contains the raster plots and decoded planar lines. The three additional hand-authored recipes can be run individually with the same driver.
