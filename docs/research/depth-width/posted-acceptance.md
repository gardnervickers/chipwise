# Posted acceptance for tapered-pocket roughing

The corrected opt-in midpoint cut reduced decoded time 18.7% on the wide
circular draft and kept both mold EM6 programs byte identical to their
originals. The straight-wall, pinched, and rounded-rectangle controls
retained their canonical paths.

NixOS on a Ryzen 9 5950X, quick profile, two Rayon workers. Original source
`9da9ea59d361a61f5349a5daee31fe4db1b00e45`. The audited candidate patch
SHA-256 was `ea93f643902b1caa1ff0c17028f4825cc2db7cd281d921a1d8266a3f281e10d1`.
Frozen source `c4561bfa6e073b4798a72df986678a17cbd48e75` matches 14 of the
15 measured production files byte for byte. The remaining file removes a
second, diagnostic-only stock query gated by `CHIPWISE_CAM_LINK_DEBUG`.
That flag was unset during the audit.

All cases use a fresh engine and a top setup with suggestions off and no
workholding. Blank growth is 2 mm per XY side and 1 mm per Z side. Program
time is decoded replay time, with a separate controller-model estimate.
Unchecked controller corner blending is a finding on several released
programs, including both arms of the wide coupon.

## Wide circular draft

The 42 × 36 × 16 mm solid has a circular pocket with radius 9 mm at Z5
and radius 13 mm at Z17, above the opening. The candidate's qualified
midpoint branch covers part of the tapered slab and retains the canonical
lower continuation. The full-depth branch declined.

| Measure | Canonical | Corrected |
|---|---:|---:|
| Decoded seconds | 1739.975 | 1415.377 |
| Controller-model seconds | 772.581 | 636.201 |
| Released lines | 38,191 | 31,208 |
| Horizontal cut heights | 38 | 38 |
| Crop excess, mm³ | 261.312 | 259.152 |
| Maximum crop excess, mm | 0.477083 | 0.477083 |
| Engagement-limited regions | 49 | 80 |
| Total engagement-limited area, mm² | 43.508 | 36.715 |
| Planning elapsed seconds | 12.092 | 21.932 |

The planning times are one shared-host observation per arm with diagnostics
and retained final stock enabled. The crop spans part X/Y ±14 mm and
Z5 to 16 mm. The posted replay removed 276 canonical excess voxels from that
crop (2.208 mm³) and added six (0.048 mm³). The remaining job stock decreased
by 2.258 mm³ and its maximum excess stayed 2.834 mm. Both arms had zero
arrival gaps, omitted cuts, simulated gouges, collisions and holds.

### Engagement

The recipe resolved a 6 mm flat mill with 22 mm cutting length and 28 mm
stickout. DOC was 10.5 mm, WOC 0.4763 mm, radial limit 15% of diameter
(45.573°), and radial/bottom allowance 0.30/0.20 mm. Programmed cutting
feed was 4999.954 mm/min at 21,067 rpm.

At 1 mm longitudinal spacing, cut angle p95 stayed 34.063°. The measured
peak changed 47.813° to 42.969°. Peak sampled axial extent stayed 6.000 mm
and p95 changed 1.180 to 2.950 mm. The peak integral of resolved angular
immersion across the axial rings stayed 3.620 mm·rad, while p95 changed
0.663 to 1.641 mm·rad. Its longer usual contact is consistent with the
deeper clearing objective. Ramp peaks stayed approximately 0.873 mm axial
and 1.953 mm·rad. The ramp axial p95 changed 0.295 to 0.872 mm. Neither arm
attributed removed stock to a lead. Unresolved cutting-contact duration
was 22.0 of 1570.0 removal-attributed cut seconds and 22.2 of 1269.0.

### Former coarse stock witness

At chart Z−8.779762, the old coarse midpoint comparison rejected a
0.000024 mm² patch. The center registers at part
(−2.610215, −9.263613, 8.220238) mm. Direct queries on the final planning
stock change that point from air to occupied. All three posted ray votes
remain air at the point.

A 121 × 121 lattice at 0.004979 mm spacing covered a 0.6025 mm square in
that plane. Planning occupancy added 0.012769 mm² in the square and
posted majority occupancy added 0.002653 mm². The largest observed
distance to an original occupied sample was 0.074690 mm for the planning
additions and 0.025390 mm for the posted additions. Both were below the
0.1 mm job comparison tolerance. X and Y posted intervals contributed
the changed votes, and Z votes were identical. The direct local check
finds redistribution within tolerance. Native planning pitch is 0.141343
mm and posted pitch is 0.2 mm, which limit the accuracy of the point votes.

## Mold and controls

| Case | DOC / WOC, mm | Canonical decoded seconds | Canonical cut heights |
|---|---:|---:|---:|
| Mold EM6 calculated | 10.5 / 0.4763 | 4198.882 | 44 |
| Mold EM6 explicit 6 mm | 6.0 / 0.3571 | 5470.511 | 44 |
| Mold EM12 | 13.0402 / 1.8000 | 381.396 | 6 |
| Manifold EM6 | | 1579.212 | 5 |
| Deep pocket with boss EM6 | | 385.869 | 2 |
| Pinched circular draft EM6 | 10.5 / 0.4763 | 146.800 | 6 |
| Rounded rectangular draft EM6 | 10.5 / 0.4763 | 3790.143 | 45 |
| Straight circular pocket EM6 | 10.5 / 0.4763 | 149.676 | 3 |

All seven controls above the straight pocket retained their original released
program, modeled counts and times, stock totals, and typed gaps. The two
mold EM6 programs, pinched and rounded drafts, and boss also matched their
archived native ray runs exactly. The EM12 local maximum rounds to the
same 7.810607 mm through the earlier region output and the current full
precision review. Its crop volume and global maximum match exactly.

The straight cylinder keeps the wide coupon's blank, floor and 9 mm floor
radius and uses a vertical wall. Canonical and opt-in runs on frozen source
both released 3300 lines, took 149.676 decoded seconds (94.168 controller
model), and retained identical native rays, typed gaps, and 199.776 mm³
registered crop excess. Maximum crop excess was 0.364781 mm in both.
The taper trial never ran.

Mold crop X12–48, Y−32 to −12, Z23 to 36 mm. The original two EM6 cases
first cut inside that pocket at Z34.8 mm. Their cropped excess was
589.059 and 592.459 mm³, and their maxima were 0.862730 and 0.930025 mm.
Dense original EM6 sampling at 72 angles, 0.2 mm axial and 0.5 mm travel
left 1768.8 of 1878.7 sampled crop cut seconds unresolved. The sampled
crop maxima were 1.500 mm axial and 78.906°. The sampled job-wide 12.8 mm
axial peak was outside the crop at line 78451, near
part (58.3491, 39.1853, 23.2) mm. Explicit-override sampling completed at
2 mm; its dense sensitivity run ended after the stock record.

The pinched cylinder tapers to radius 2 mm at Z5. The rounded rectangular
coupon uses a 48 × 42 × 18 mm block, a 24 × 17 mm pocket at Z5, 3.25 mm
floor corners, and 3.5 mm outward growth at Z19. Its corner radius at
the Z5.2 cut is 3.30 mm, equal to the tool radius plus radial leave.
The corrected schedule declines both independent boundary cases and keeps
their exact released text and native ray stock. Rounded crop excess
stays 396.668 mm³, maximum 0.710825 mm. Its midpoint witness in an earlier
strict trial comprised five pieces totaling 0.009044 mm² on the two
+Y corners at Z8.790816, with box-center normal distances of 0.448 to
0.473 mm from the true wall.

## Reproduction

Use independent disposable checkouts at `9da9ea59d` and `955fd066a`.
Copy the driver and generators from the latter to both checkouts. The
boolean override below applies to that historical comparison. For the
current three-way choice, use the [traversal benchmark](traversal-acceptance.md).
Generate STEP
inputs once, then use those same bytes in both arms. Other STEP inputs
are already tracked.

```sh
d=docs/research/depth-width
scratch=$(mktemp -d)
mkdir -p "$scratch/voxels"
nix develop .#trials -c python3 "$d/drafted_coupons.py" "$scratch"
cp "$d/roughing_depth_order.rs" crates/chipwise/tests/
export RAYON_NUM_THREADS=2
export CW_ROUGHING_COUPONS="$scratch"
export CW_ROUGHING_VOXELS_DIR="$scratch/voxels"
export CW_ROUGHING_CASES=wide-draft,pinched-draft,rounded-draft,straight-pocket
export CW_ROUGHING_ENGAGEMENT_MM=1
unset CW_ROUGHING_DEPTH_FIRST CHIPWISE_CAM_TIMINGS
nix develop -c cargo test --profile quick -p chipwise --test roughing_depth_order -- --ignored --nocapture > "$scratch/audit.log" 2>&1
```

Set `CW_ROUGHING_DEPTH_FIRST=1` on the candidate and write to separate
voxel and log locations. On shared NixOS, `../bin/chipwise-build cargo test`
can replace `nix develop -c cargo test`. For the mold and stock controls set
`CW_ROUGHING_CASES=mold-em6,mold-em6-sd6,mold-em12,manifold-em6,deep-boss-em6`
and engagement spacing to 2 mm. Set `CHIPWISE_CAM_TIMINGS=1` in both arms
when measuring planning elapsed time alongside the branch decisions.

For the circular midpoint, run the wide case with
`CW_ROUGHING_SLICE_MM='[-2.91146493911743,-2.30896493911743,-9.56486337661743,-8.96236337661743,8.220238,0.005]'`.
The fields are part-frame X and Y bounds, Z, and maximum XY probe pitch.
Pass the pair of `wide-draft-slice.csv` files to
[excess_delta.py](excess_delta.py), with tolerance 0.1 as the optional third
argument. For registered native excess voxels, pass the corresponding
`wide-draft.csv` pair. Engagement values come from sampled pre-contact
stock on the decoded replay. Physical cutting loads remain unverified.
