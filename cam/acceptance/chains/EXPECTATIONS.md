# Four-feature milling coupon

The CAD model uses millimetres. The intended blank is a pre-sized 110 × 72 ×
16 mm plate with bounds X [0, 110], Y [0, 72], Z [−16, 0]. Program zero is
the lower-left XY corner of the top surface. A fixed-axis cutter approaches
from +Z. The blank's outer faces already match the target, so facing and
outer contouring are optional process choices. Aluminum is the assumed
material for the geometric manufacturability review.

| Feature | Target material removal | Exact finished envelope for a 6 mm flat end mill |
|---|---|---|
| Rounded rectangular pocket | XY center (30, 46), X [11, 49], Y [34, 58], four R5 corners, flat floor Z −5 | Wall-finish cutter centers follow the inset rounded rectangle X [14, 46], Y [37, 55] with R2 corners, at the floor depth for the final wall pass. Floor coverage extends to the wall with the cutter swept around the inset. |
| Rotated capsule slot | XY center (75, 48), 34 mm total length, 12 mm width, axis +25° from +X, flat floor Z −8. The two radius-6 caps are centered at (75, 48) ± 11(cos 25°, sin 25°). | Wall-finish cutter centers follow a 28 × 6 mm capsule at the same rotation. The cap centers stay fixed and the centerline cap radius is 3 mm. Floor coverage includes both ends and the straight section. |
| Two through bores | Diameter 6 mm, with axes at (24, 16) and (51, 17), through Z −16. | A diameter-6 twist drill must remain on each XY axis through the cut. Account for point length when judging whether the full diameter breaks through the bottom. Interpolation with a smaller cutter is also geometrically valid. |
| Edge-open recess | X [93, 110], Y [8, 24], open at X = 110. The two inboard corners are R5, centered at (98, 13) and (98, 19). Flat floor Z −4. | The inboard straight wall has cutter centers at X = 96 for Y in [13, 19], with R2 corners and side centerlines at Y = 11 and 21. Approach and exit can cross X = 110 when clear of workholding. Clear the floor to the mouth without enlarging the two side boundaries. |

The stock volume is 126720 mm³. The target volume is exactly
119660 − 751π mm³, about 117300.664 mm³. Removed volume is the sum of
five nonintersecting regions:

- Pocket, 5(812 + 25π) mm³.
- Slot, 8(264 + 36π) mm³.
- Bores, 288π mm³ for the pair.
- Recess, 4(222 + 12.5π) mm³.

Use the actual cutter geometry and resolved work coordinates when comparing
a generated program against these expectations. The cutter-center envelopes
assume zero finish allowance. Tool order, strategy, cut count, arc encoding,
and separate rough and finish passes can vary. A roughing-only result should
be judged against its declared allowance. With stock simulation available,
compare the cutter swept volume to the corresponding removal region and
check for gouges into the target solid. For through bores the relevant lower
limit is full-diameter breakthrough. For the edge-open recess the stock
boundary clips the expected swept removal. Check that rapids and linking
moves clear the remaining stock and the chosen fixture.

No machine, toolholder, workholding geometry, offsets, tolerance, feeds, or
speeds are encoded by the model. The part is for offline acceptance and
geometric comparison.

Regenerate and verify the STEP with `cad run generate.py` from this directory
or `python generate.py` in a Python environment with build123d installed.
