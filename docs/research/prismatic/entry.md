# Lead geometry and witness locations on the locating plate

This experiment uses the finished plate recipe and decoded posted motion.
The baseline rerun produced the same 697,412-byte program as the selected
Workbench job. All coordinates are in the plate setup, with +Z up. Angles
are viewed from +Z. All finish tools run with M3.

## Baseline

| Feature | Posted entry, cut and exit |
| --- | --- |
| Closed boss | Eight clockwise circles, two radial passes at each of Z15.0125, Z12.025, Z9.0375 and Z6.05. Each enters tangentially on a 1.5 mm quarter arc at −45° from the boss centre (29, 29). The 1.5 mm exit arc starts at the same azimuth as the entry on all eight passes. The finish centreline radius is 10.0225 mm. |
| Closed keyway | Four counterclockwise loops with 1 mm quarter arcs. At the upper finish pass the +X long wall joins the cut at (67.9775, 29, 14.525), feeds in +Y, and exits from the same join. The entry and exit turn into the keyway at Y28 and Y30. |
| Open relief | Four traversals. At the upper finish pass the cutter approaches from X89.5, joins at (88, 37.9775, 13.525), follows the U and leaves at (88, 20.0225, 13.525). The exit swings out to X89.5. The deeper level adds vertical lead arcs where needed. The open ends lie beyond the free stock edge and are away from the radiused back of the relief. |

The first roughing entry follows a descending, turning G1 sequence from
Z18.0648 to Z13.2 over 1,597 blocks. The first rest entry descends from
Z18.0648 to Z12.0824 over 932 G1 blocks in the keyway. Mean downhill angles
from accumulated XY lengths are 2.864° and 2.766°. Across the two roughers
the posted stream has 10 and 2 contiguous ramp sequences, totaling 4,377
and 1,022 G1 blocks. These are roughing strategy entries, separate from
the wall leads. Across the two roughers, the exact-path model estimates
2,215 s versus 834 s from decoded feeds and links. The difference applies
to the full roughing operations, including the finely segmented entries.

## Seam, overlap and direction

| Single edit | Posted result |
| --- | --- |
| Set boss start point to (22, 29) | All eight loops joined at 180°, still clockwise. The finish join moved from (36.087, 21.913) to (18.9775, 29), a 135° shift. Nominal 1.5 mm leads fit on both upper passes. At the lower levels the engine shortened five leads per end to 0.375 or 0.75 mm and substituted another entry and exit on one pass. Typed planning records point to stock at the outer lead endpoint starting at Z12.025. |
| Add 2 mm boss finishing overlap | All eight loops kept the baseline join. Each cut continued past that point before the tangent exit, by 11.101° on the relief pass and 11.433° on the finish pass. Feed geometry grew 16.000 mm across the operation, including the four offset loops. Decoded operation time grew 0.983 s. |
| Reverse boss to conventional | The closed cut switched from G2 to G3 and the same seam was used. Entry and exit sides relative to travel swapped. Total fed distance remained 558.366 mm. With M3, this changes cut direction against the same physical wall. |
| Reverse relief to conventional | The approach swapped to its lower open end at (88, 20.0225) on the upper finish pass. All four U-shaped cuts reversed. Both exits stayed outside the plate and the operation kept its 171.219 mm of fed distance. |

## Lead shape and limits

The shaped-leads recipe changes three operations. The posted boss entry
has a 0.75 mm, 60° XY arc, a 0.5 mm tangent line and a 0.5 mm vertical
turn. The turn is emitted as three G1 chords in an oblique plane. Its
independent exit uses a 1 mm, 45° XY arc. The last pass also raises the
exit by 1.5 mm through a vertical arc. The planner can add this lift to
an otherwise accepted horizontal lead. All eight joins stay at −45°.
The boss operation feeds 19.574 mm less overall.

On the keyway the 5 mm quarter-circle request produces 2.5 mm quarter
arcs at all four entries and all four exits. The planning record reports
scale 0.5 and stock blocking the outer end for each of the eight
attempts. Fed distance rises from 305.310 to 324.167 mm. The relief’s
start-point pick at (88, 41) and its 2 mm overlap request leave the
decoded cut and lead samples byte-identical to baseline. These are closed
contour controls. Cut direction does affect the open path.

The programmed boss seam and the keyway midpoint concentrate join
events at one location on each wall. Overlap moves the departure point
away from the arrival point, while the relocated boss seam puts both
events in the tighter west gap. A shorter or differently shaped lead
changes the motion around the join even when the nominal wall contour
is preserved. The sample model describes residual material and contact
checks. It cannot resolve blemishes from tool deflection, runout,
controller settling or recutting at a seam.

## Replay and coverage

The baseline and five nonzero-lead variants emitted all 13 operations,
with no holds, pass omissions, sampled gouges or collisions. In each
run the analytic stock inspection matched all 79,690 sampled wall
crossings with no measured overcut and at most 0.024 mm of normal stock
left. The independent planar sweep found zero uncovered floor area more
than 0.1 mm inside each face. The open reversal and shaped-leads run
retained byte-identical native stock intervals. Changes to the boss seam,
overlap or direction changed the interval bytes, with less than 0.001 mm³
difference in retained volume in these runs.

Setting keyway lead-in radius to zero, with no line and copied lead-out,
refused keyway wall finishing. The setup still emitted a partial program
with 12 operations and zero replay holds or gouges. The full-plate driver
returned failure for the missing operation. Retained volume rose
4.590 mm³. The keyway's worst measured normal residual rose from
0.0236 to 0.0464 mm, and its boundary residual-ray count rose from 24 to 28.
The keyway floor still passed the planar interior coverage check. This
case separates operation completeness from replay safety and remaining
floor coverage.

## Reproduce

Build the example at the same kernel revision as the [plate study](README.md).
Run the cases in separate directories. The zero-lead case is expected to
leave motion and stock evidence and return a nonzero exit.

```sh
study=docs/research/prismatic
out=$(mktemp -d)
cp "$study/plate_plan.rs" crates/chipwise/examples/plate_plan.rs
cargo build --locked --profile quick -p chipwise --example plate_plan
python3 "$study/entry_recipes.py" "$study/recipe.json" "$out/recipes"
mkdir "$out/runs"
for recipe in "$out/recipes/"*.json; do
  name=$(basename "$recipe" .json)
  run="$out/runs/$name"
  if CW_PLATE_EXPORT=1 RAYON_NUM_THREADS=2 target/quick/examples/plate_plan \
      "$study/plate.step" "$recipe" "$run"; then
    test "$name" != zero-lead || exit 1
  else
    test "$name" = zero-lead && test -f "$run/summary.json" || exit 1
  fi
  python3 "$study/inspect_stock.py" --vertical-only --z-tolerance-mm .05 \
      "$run/stock-grid.json" "$run/stock-runs.csv" > "$run/entry-stock.json"
  python3 "$study/floor_check.py" "$run/motion.csv" '{"31":25,"5":8,"3":4,"4":6}' \
      > "$run/entry-floor.json"
done
python3 "$study/entry_motion.py" "$out/runs/"* > "$out/motion-summary.json"
```

The recipe generator records the exact requested settings. The motion
summary reports the realized coordinates, lead outcomes and stock hashes.
The planar check requires Shapely 2. These are single runs on one simulated
plate and do not predict the appearance of the seams on a machine.
