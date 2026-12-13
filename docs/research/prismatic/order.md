# Floor and wall finishing order on the locating plate

The keyway required floor-first sequencing with the selected tool and
incoming stock. The stepped bowl reached the same sampled geometry in
both orders, while the open relief shifted all its remaining removal to
the floor pass when that pass ran first.

The trials used the same STEP, facing and Adaptive roughing prefix, face
selections, cutters, operation parameters, vise and 0.2 mm replay grid.
The 4 mm flat finished the keyway, and the 6 mm flat finished the bowl
and relief. The keyway and bowl floor passes used 0.035 mm radial
allowance. The relief floor used the default allowance. The original
[recipe](recipe.json) uses floors-first for the keyway and bowl and
walls-first for the relief.

## Chronological stock removal

The volumes below come from post replay attributed by operation. For the
bowl, floors include the lower floor and the shelf. Walls include both
wall levels and the boss.

| Region | Floors before walls, mm³ | Walls before floors, mm³ |
| --- | ---: | ---: |
| Keyway | Floor 402.453 → walls 4.590 | Walls refused → floor 402.453 |
| Stepped bowl | Floors 758.350 → walls 19.087 | Walls 729.567 → floors 47.871 |
| Open relief | Floor 152.526 → walls 0.000 | Walls 130.764 → floor 21.762 |

- **Keyway.** The wall entry at X67.68, Y29.00, Z11.05 was refused with
  incoming stock 1.1 mm above the tool tip. The subsequent floor
  completed, and the posting decision allowed the partial program. The
  omitted wall makes the job incomplete. In the floor-first sequence,
  the same wall operation found an admissible entry and cut the
  remaining stock. The sampled maximum normal wall residual fell from
  0.04640 to 0.02360 mm.
- **Bowl.** The wall group removed 19.087 mm³ after the lower floor and
  shelf had cut. The same wall group took the bulk of the finish stock
  when scheduled first. The lower floor still removed 37.700 mm³ and the
  shelf 10.171 mm³ afterward. The shared edge is approached from both
  operations. Those group totals measure each operation's stock removal
  across its full path. Identifying the last material-removing move at
  an individual point would require spatial removal provenance.
- **Open relief.** The floor-first wall path still emitted and had
  161.80 mm of decoded cutting motion, but removed zero sampled volume.
  The floor's sweep already reached the sampled wall geometry. In the
  wall-first order, both operations removed stock. A cut move label or
  later position in the program is insufficient evidence that the cutter
  changed that edge.

## Cutter direction and geometric checks

On the straight west sides of the keyway, lower bowl and shelf, the
checked floor and wall cuts near tangency ran along the wall in both
orders where they emitted. The closed contours have no open horizontal
mouth through which those passes can enter or exit. The keyway refusal
concerns descent to a starting location, before this tangent motion.

At the relief's open X88 edge, the wall profile runs into the plate on
the north side, from X88 toward X80 at Y≈37.98 on the finish pass. It
runs out toward X88 on the south side at Y≈20.02. The 6 mm tool still
straddles the mouth on the short leads beyond X88. The floor cleanup
at Z9 runs out to X88 on the south side, travels along X88 toward the
north side, and runs back in. These directions were the same in both
orders. They describe tool-centre motion relative to the plate. The
replay subtracts swept geometry. Burr formation, location and removal
would require physical observations.

The floors-first, original mixed and walls-first-with-keyway-exception
jobs emitted all 13 operations with zero pass omissions, sampled gouges,
collisions or holds. Their final stock interval lists were byte-identical.
All 79,690 sampled wall crossings matched their expected transition.
The largest normal residual was 0.02368 mm. The independent planar
flat-tool sweep found zero uncovered area more than 0.1 mm inside each
floor boundary. The wall transition check excluded levels within
0.15 mm of a horizontal face.
The wall-first trial with the keyway refusal had the same floor
coverage and larger residual only on the keyway. Its overall replay
leftover scalar still reported zero. None of these samples resolve
thin stock between rays or the exact junction of two faces.

## Reproduce

Build the example as described in the [plate study](README.md) at
`f41b927b7`, using the version of [plate_plan.rs](plate_plan.rs) that
exports stable IDs and pass omissions. The NixOS driver used here was
`/tmp/cw-plate/plate-plan-omissions`. Retain the step, recipe and the
summary, stock and motion outputs for each run. Set `PLATE_PLAN` to
the example binary if it lives outside the default target directory.

```sh
study=docs/research/prismatic
plate_plan=${PLATE_PLAN:-target/quick/examples/plate_plan}
out=$(mktemp -d)
for order in floors-first walls-first walls-first-keyway-exception; do
  run="$out/$order"
  if CW_PLATE_EXPORT=1 RAYON_NUM_THREADS=2 nice -n10 \
    "$plate_plan" "$study/plate.step" "$study/order-$order.json" "$run"; then
    :
  elif [ "$order" != walls-first ] || [ ! -f "$run/summary.json" ]; then
    exit 1
  fi
  jq '{omitted, pass_omissions, stock, release: [.release[] | {eligible, holds}],
    removal: [.operations[] | [.name, .motion.removed_mm3, .reason]]}' "$run/summary.json"
  python3 "$study/inspect_stock.py" --z-tolerance-mm .05 \
    "$run/stock-grid.json" "$run/stock-runs.csv"
  python3 "$study/floor_check.py" "$run/motion.csv" '{"31":25,"5":8,"3":4,"4":6}'
done
python3 "$study/order_directions.py" "$out/floors-first" \
  "$out/walls-first" "$out/walls-first-keyway-exception"
```

Use [floors first](order-floors-first.json), [walls first](order-walls-first.json)
and [walls first with a keyway exception](order-walls-first-keyway-exception.json)
as separate inputs. The all-walls-first example exits unsuccessfully as
expected after exporting its incomplete-job evidence. The planar check
uses Shapely 2.
