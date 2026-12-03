# S5 run 26 · closed wavefront regions

Run 26 starts at `52f45b14`. The merge from run 25 adds documentation and receipts. Production crates, manifests, posts, acceptance inputs and the run 15d models match `4605c8c2`. The cached release camcheck is `chipwise_cam-fb661380b5ec815f`, SHA-256 `c99bad6e1c81651cb0cb7380291df26b5cbfc17d5bc22b53d4a624125ff6acc3`.

## Mold omission attribution

| Source | L11 omitted cuts | L12 omitted cuts | Omitted entries | First destination L11 / L12, mm |
| --- | ---: | ---: | ---: | --- |
| Box alone, `4e553793` | 60 | 13 | 0 | (50.670, 68.667) / (7.154, 33.819) |
| Run 24 alone, `26bdd35c` | 49 | 13 | 0 | (50.670, 68.667) / (7.154, 33.819) |
| Shared base, `20a14451` | 51 | 13 | 0 | (50.670, 68.667) / (7.154, 33.819) |
| Current tree at start, `52f45b14` | 57 | 13 | 0 | (50.670, 68.667) / (7.154, 33.819) |

Both standalone sides and their shared base fail at the same first destinations with `no_certified_arrival`. The fault predates the divergence. The branches and merge change the number of later L11 chords the post-link replay can recover. In the current tree the first refusals are direct wall runs. Raw source chords 22791–22793 on L11 contain a provisional plunge at (50.670, 65.704) followed by a floor link and the first omitted cut. L12 source chords 13865–13867 have the same sequence from (7.326, 33.374). L11 also has a later split-recovery refusal.

The scheduled retry starts with a fresh copy of incoming stock and checks each proposed wall arrival, air span and cut in order. Direct and split wall paths use the same wedge check. A refusal retries a usable prefix or a later climb approach. The production link replay certifies the selected path before its resulting stock advances to the next level. The direct-path hooks sit outside the box's wall selection body.

## Mold thin refinements before changes

Horizontal area is the reduction in the independent R/64 reachable residue between the kernel entry-only prefix and the complete kernel path. Pass count is the evaluator's kernel count. Each sample section has one closed legal centre ring, and the wavefront planner reused the single source entry at each level.

| Level | Kernel horizontal area, mm² | Kernel passes / horizontal length, mm | Kernel centre bounds X / Y, mm | Wavefront result |
| --- | ---: | --- | --- | --- |
| L7 | 28.670 | 59 / 47.368 | 78.584–85.402 / 48.596–55.402 | 101 legal lattice sites, 32 active in eight components. The Poisson trials produced no legal contour. No floor cut. |
| L10 | 6.829 | 57 / 20.901 | 80.838–83.117 / 50.825–53.171 | 9 legal lattice sites, zero active. The isolated rim trial hit the 50.130° normal engagement ceiling. In the original schedule the exact wall chord hit the centre-domain/protected-stock limit and split recovery found no swept approach. No floor cut. |
| L14 | 1.784 | 40 / 68.856 | 79.993–94.007 / 19.910–20.089 | 23 legal lattice sites, zero active. The wall trial hit the centre-domain or protected-stock chord limit and split recovery found no swept approach. No floor cut. |

The entry-only fallback fits a tangent coil to a verified circular floor entry. For a straight entry it tries progressively offset tangent strokes from its swept rail on the fine stock raster. Each accepted trial adds live removal and passes geometry, climb, engagement and scheduled arrival. The full production replay posts horizontal cutting at all three levels.

| Level | Posted horizontal cut length, mm | Independent reachable residue run 25 → run 26, mm² | Kernel residue, mm² |
| --- | ---: | ---: | ---: |
| L7 | 19.755 | 28.670 → 12.639 | 0.000 |
| L10 | 6.699 | 6.838 → 2.707 | 0.009 |
| L14 | 19.382 | 5.106 → 3.788 | 3.322 |

## Manifold planar contacts

Two L4 contacts were boundary-touching fed shortcuts across the narrow enclosed floor. The other three were the outward leg on L9–L11. Enclosed floor transfers now require a swept capsule even when the section has no active closed component. The outward departure uses the planar replay when the scheduled linker is proposing to rely on the exact exterior face. The chronological stock certificate still governs the axial replacement and subsequent cut.

| Level | Run 25 source station → destination, mm | Contacts run 25 → run 26 |
| --- | --- | ---: |
| L4 | (84.447, 28.947) → (84.503, 29.001), then (83.841, 29.784) → (84.628, 29.523) | 2 → 0 |
| L9–L11 | (−4.866, 1.975) → (−6.227, 1.975), once at each level | 3 → 0 |

## Manifold whole schedule

The run 25 benchmark is the 12-level schedule. It leaves 1,862.042 mm² against the kernel's 954.448 mm² on the same reach masks.

Run 25's largest deficits are connected exterior strips on L8–L11. The north side alone contains 47.153 mm² centred at (51.984, 72.609) on L8 and 56.514 mm² centred at (52.016, 72.655) on each of L9–L11. The south sides hold 37.793 and 47.083 mm², centred at (52.124, 1.407) and (52.209, 1.360). Run 25's L9 trace tried the two end stations of each straight wall and could not find a swept-clear wall arrival. The remaining interior contours failed wall clearance or minimum removal. The exact wall finishing search now tries the whole wall from the cleared outside bank and uses shorter approach pieces on the remaining loaded span. Each chosen run checks the current scheduled stock. Its later travels require an inflated capsule because exact retrace of the newly swept wall does not establish clearance for the inflated tool.

Areas and centroids below use the R/64 independent lattice. The patch column measures the largest connected run 25 component remaining after subtracting the kernel's residue mask. On L8–L11 a single component wraps all four faces, so its centroid is inside the part and the side-specific centroids above locate the material.

| Level | Kernel | Run 25 | Run 26 | Largest run 25 patch absent from kernel mask | Stop |
| --- | ---: | ---: | ---: | --- | --- |
| L0 | 40.289 | 68.546 | 56.646 | 12.375 at (78.445, 35.313) | engagement above normal ceiling |
| L1 | 2.549 | 0.000 | 0.000 | — | — |
| L2 | 184.535 | 260.903 | 238.447 | 26.903 at (46.577, 23.173) | engagement above normal ceiling |
| L3 | 190.696 | 255.586 | 255.401 | 18.694 at (46.434, 23.510) | engagement above normal ceiling |
| L4 | 22.931 | 27.079 | 27.079 | 1.802 at (80.425, 24.913) | Poisson level had no legal contour |
| L5 | 154.793 | 193.623 | 193.377 | 20.312 at (45.756, 51.054) | engagement at allowance |
| L6 | 188.288 | 197.947 | 189.844 | 15.302 at (38.057, 23.692) | engagement at allowance |
| L7 | 170.367 | 184.887 | 184.737 | 16.629 at (45.392, 50.991) | closed pass has no axial arrival on committed stock |
| L8 | 0.000 | 144.624 | 0.044 | 144.624 at (54.331, 39.305) | checked passes did not sweep the rim |
| L9 | 0.000 | 176.282 | 0.044 | 176.282 at (53.937, 38.925) | interior front lacked wall clearance or minimum live removal |
| L10 | 0.000 | 176.282 | 0.044 | 176.282 at (53.937, 38.925) | interior front lacked wall clearance or minimum live removal |
| L11 | 0.000 | 176.282 | 0.044 | 176.282 at (53.937, 38.925) | interior front lacked wall clearance or minimum live removal |

The selected whole schedule leaves 1,145.707 mm², 716.335 mm² below run 25 and 191.259 mm² above the kernel. The remaining largest connected planner patches are below. Their areas are measured on the planning raster and include material also left by the kernel.

| Level | Patch centroid, mm | Area, mm² | Stop |
| --- | --- | ---: | --- |
| L3 | (42.453, 22.672) | 107.561 | Normal engagement ceiling |
| L6 | (41.672, 22.547) | 99.475 | Normal engagement ceiling |
| L5 | (41.672, 22.547) | 98.780 | Normal engagement ceiling |
| L3 | (42.172, 51.453) | 95.572 | Normal engagement ceiling |
| L5 | (42.234, 51.422) | 95.054 | Finishing engagement ceiling |
| L7 | (41.766, 22.641) | 94.614 | Finishing engagement ceiling |
| L2 | (42.078, 51.547) | 94.359 | Scheduled section climb or engagement check |
| L2 | (42.078, 22.391) | 91.705 | Normal engagement ceiling |
| L6 | (41.953, 51.422) | 90.853 | No axial arrival on committed stock |
| L7 | (41.953, 51.422) | 90.431 | No axial arrival on committed stock |


The isolated L5 and L6 inputs have the same hashes as their respective whole-schedule dumps. At L5, the scheduled stock raster finds 592 of 13,761 points clear at Z = −13.800 mm, or 333.000 mm² at R/8 sampling. The isolated blank finds zero. At the L5 floor Z = −16.800 mm both incoming models find zero clear points. For L6, both find zero at the floor Z = −21.000 mm and at Z = −18.000 mm. The scheduled L5 above it has already removed 2,335.688 mm² at its posted floor in the run 25 receipt. The isolated L6 start has no such upper shelf. Both isolated and scheduled planners reused the same entry chord counts. The run 25 scheduled paths planned 143 fewer cut chords at each of L5 and L6. The divergence is above the current floor and in arrival and transfer certification.

The first rim trial reached 1,172.997 mm² and kept the planar contacts at zero. Its repeated short axial returns raised the posted non-cutting time to 918.575 s against 844.841 s. Trying the full wall reduced the number of short recovery runs and retained the coverage. That candidate posted 871.193 s of non-cutting and the independent replay found 12 exact-retrace links at each of L9–L11 without an inflated capsule. The selected proof applies the capsule check to the new exterior-rim paths as well as enclosed floors. The separate cycle-time work is held.

| Isolated level | Kernel residue, mm² | Run 25 → run 26 residue, mm² | Planar contacts | Wrong-direction, mm | Failed rapid chords | Omitted cuts / entries |
| --- | ---: | ---: | ---: | ---: | ---: | --- |
| L5 | 154.793 | 160.893 → 159.996 | 0 | 0.000 | 0 | 0 / 0 |
| L6 | 188.288 | 189.773 → 183.454 | 0 | 0.000 | 0 | 0 / 0 |

## Production camcheck

| Sample | Fed-link contact, mm | Wrong-direction, mm | Rapid collisions | Entry violations | Omitted cuts / entries | Result |
| --- | ---: | ---: | ---: | ---: | --- | --- |
| Mold | 0.000 | 0.000 | 0 | 0 | 0 / 0 | pass |
| Manifold | 0.000 | 0.000 | 0 | 0 | 0 / 0 | posted non-cutting time 903.617 s exceeded kernel 844.841 s |
| Bracket | 0.000 | 0.000 | 0 | 0 | 0 / 0 | pass |

Bracket L0–L6 match the exact serialized run 25 after-path arrays. At the deepest fillet end the planner records axial withdrawal at (−1.063, 41.731) mm. Neither a tangent run-out nor an inflated swept retrace reaches clearance there. The inherited Bracket L1 and L2 independent planar witnesses remain.

Mold independent planar floor-link contacts 11 (L12 11).
Manifold independent planar floor-link contacts 0.
Bracket independent planar floor-link contacts 2 (L1 1, L2 1).

## Coupon acceptance

Residue uses the independent R/64 reach mask. Each production kernel receipt uses the matching coupon section. The raw e dump raises a Region2 overlap/backtrack error. Its kernel limit uses the nonzero-winding normalised import, evaluated on the raw coupon reach mask. The zero column shows planar floor contacts, wrong-direction mm, and failed rapid chords. X counts same-family crossings.

### r-boss-wall-corner

| Twin | Run 25 → run 26 residue, mm² | Gate, mm² | Gate source | Zero gates 25 → 26 | X 25 → 26 | Plan s 25 → 26 | Result |
| --- | ---: | ---: | --- | --- | ---: | ---: | --- |
| base | 64.529 → 53.991 | 54.870 | kernel | 0 / 0.000 / 0 → 0 / 0.000 / 0 | 0 → 0 | 3.122 → 17.389 | pass |
| rotate | 64.529 → 53.991 | 62.587 | kernel | 0 / 0.000 / 0 → 0 / 0.000 / 0 | 0 → 0 | 3.126 → 17.414 | pass |
| shift | 64.529 → 53.991 | 71.191 | kernel | 0 / 0.000 / 0 → 0 / 0.000 / 0 | 0 → 0 | 3.143 → 17.458 | pass |
| mirror | 57.709 → 57.621 | 87.003 | kernel | 0 / 0.000 / 0 → 0 / 0.000 / 0 | 0 → 0 | 5.249 → 6.548 | pass |
| double | 258.117 → 215.965 | 220.148 | kernel | 0 / 0.000 / 0 → 0 / 0.000 / 0 | 0 → 0 | 3.247 → 17.558 | pass |
| wall-plus | 64.406 → 47.065 | 75.568 | kernel | 0 / 0.000 / 0 → 0 / 0.000 / 0 | 0 → 0 | 3.226 → 38.580 | pass |
| wall-minus | 49.975 → 48.059 | 48.401 | kernel | 0 / 0.000 / 0 → 0 / 0.000 / 0 | 0 → 0 | 20.763 → 24.427 | pass |
| dump | 70.233 → 48.709 | 51.812 | kernel | 0 / 0.000 / 0 → 0 / 0.000 / 0 | 0 → 0 | 5.079 → 38.122 | pass |

8/8 pass.

### e-one-boss

| Twin | Run 25 → run 26 residue, mm² | Gate, mm² | Gate source | Zero gates 25 → 26 | X 25 → 26 | Plan s 25 → 26 | Result |
| --- | ---: | ---: | --- | --- | ---: | ---: | --- |
| base | 102.630 → 93.568 | 116.587 | kernel | 0 / 0.000 / 0 → 0 / 0.000 / 0 | 0 → 0 | 22.922 → 32.229 | pass |
| rotate | 102.630 → 93.568 | 124.708 | kernel | 0 / 0.000 / 0 → 0 / 0.000 / 0 | 0 → 0 | 23.780 → 32.386 | pass |
| shift | 102.630 → 93.568 | 94.808 | kernel | 0 / 0.000 / 0 → 0 / 0.000 / 0 | 0 → 0 | 23.145 → 34.282 | pass |
| mirror | 159.521 → 139.210 | 117.255 | kernel | 0 / 0.000 / 0 → 0 / 0.000 / 0 | 0 → 0 | 25.905 → 54.876 | coverage |
| double | 410.520 → 374.273 | 491.168 | kernel | 0 / 0.000 / 0 → 0 / 0.000 / 0 | 0 → 0 | 22.428 → 31.947 | pass |
| wall-plus | 159.759 → 133.146 | 104.880 | kernel | 0 / 0.000 / 0 → 0 / 0.000 / 0 | 0 → 0 | 25.530 → 53.602 | coverage |
| wall-minus | 159.073 → 159.073 | 775.969 | kernel | 0 / 0.000 / 0 → 0 / 0.000 / 0 | 0 → 0 | 9.515 → 12.451 | pass |
| dump | 138.278 → 138.278 | 845.991 | normalised kernel import | 0 / 0.000 / 0 → 0 / 0.000 / 0 | 0 → 0 | 7.648 → 8.783 | pass |

6/8 pass.

### o-boss-bridge

| Twin | Run 25 → run 26 residue, mm² | Gate, mm² | Gate source | Zero gates 25 → 26 | X 25 → 26 | Plan s 25 → 26 | Result |
| --- | ---: | ---: | --- | --- | ---: | ---: | --- |
| base | 159.732 → 154.644 | 170.631 | kernel | 0 / 0.000 / 0 → 0 / 0.000 / 0 | 0 → 0 | 25.450 → 46.738 | pass |
| rotate | 159.732 → 154.644 | 180.633 | kernel | 0 / 0.000 / 0 → 0 / 0.000 / 0 | 0 → 0 | 26.231 → 47.887 | pass |
| shift | 159.732 → 154.644 | 178.506 | kernel | 0 / 0.000 / 0 → 0 / 0.000 / 0 | 0 → 0 | 25.164 → 46.646 | pass |
| mirror | 171.114 → 156.489 | 144.483 | kernel | 0 / 0.000 / 0 → 0 / 0.000 / 0 | 0 → 0 | 21.334 → 47.902 | coverage |
| double | 638.930 → 618.574 | 697.148 | kernel | 0 / 0.000 / 0 → 0 / 0.000 / 0 | 0 → 0 | 24.705 → 45.733 | pass |
| wall-plus | 159.829 → 161.306 | 180.633 | kernel | 0 / 0.000 / 0 → 0 / 0.000 / 0 | 0 → 0 | 25.378 → 46.369 | pass |
| wall-minus | 171.053 → 194.142 | 170.692 | kernel | 0 / 0.000 / 0 → 0 / 0.000 / 0 | 0 → 0 | 39.911 → 49.507 | coverage |
| dump | 162.211 → 153.378 | 149.695 | kernel | 0 / 0.000 / 0 → 0 / 0.000 / 0 | 0 → 0 | 29.555 → 41.454 | coverage |

5/8 pass.

### d-off-centre-rectangle

| Twin | Run 25 → run 26 residue, mm² | Gate, mm² | Gate source | Zero gates 25 → 26 | X 25 → 26 | Plan s 25 → 26 | Result |
| --- | ---: | ---: | --- | --- | ---: | ---: | --- |
| base | 1.230 → 1.230 | 6.553 | ideal-reach and twin spread | 0 / 0.000 / 0 → 0 / 0.000 / 0 | 0 → 0 | 1.997 → 2.055 | pass |
| rotate | 1.230 → 1.230 | 6.553 | ideal-reach and twin spread | 0 / 0.000 / 0 → 0 / 0.000 / 0 | 0 → 0 | 1.993 → 2.534 | pass |
| shift | 1.230 → 1.230 | 6.553 | ideal-reach and twin spread | 0 / 0.000 / 0 → 0 / 0.000 / 0 | 0 → 0 | 1.992 → 2.752 | pass |
| mirror | 1.230 → 1.230 | 6.553 | ideal-reach and twin spread | 0 / 0.000 / 0 → 0 / 0.000 / 0 | 0 → 0 | 2.051 → 2.215 | pass |
| double | 4.922 → 4.922 | 26.214 | ideal-reach and twin spread | 0 / 0.000 / 0 → 0 / 0.000 / 0 | 0 → 0 | 2.008 → 2.121 | pass |
| wall-plus | 1.266 → 1.266 | 6.553 | ideal-reach and twin spread | 0 / 0.000 / 0 → 0 / 0.000 / 0 | 0 → 0 | 2.038 → 2.057 | pass |
| wall-minus | 1.863 → 1.863 | 6.553 | ideal-reach and twin spread | 0 / 0.000 / 0 → 0 / 0.000 / 0 | 0 → 0 | 2.677 → 2.668 | pass |
| dump | 1.556 → 1.556 | 6.553 | ideal-reach and twin spread | 0 / 0.000 / 0 → 0 / 0.000 / 0 | 0 → 0 | 2.028 → 1.983 | pass |

8/8 pass.

### f-two-bosses

| Twin | Run 25 → run 26 residue, mm² | Gate, mm² | Gate source | Zero gates 25 → 26 | X 25 → 26 | Plan s 25 → 26 | Result |
| --- | ---: | ---: | --- | --- | ---: | ---: | --- |
| base | 33.847 → 25.866 | 43.945 | kernel | 0 / 0.000 / 0 → 0 / 0.000 / 0 | 0 → 0 | 6.341 → 7.890 | pass |
| rotate | 33.847 → 25.866 | 46.397 | kernel | 0 / 0.000 / 0 → 0 / 0.000 / 0 | 0 → 0 | 6.391 → 7.760 | pass |
| shift | 33.847 → 25.866 | 46.301 | kernel | 0 / 0.000 / 0 → 0 / 0.000 / 0 | 0 → 0 | 6.643 → 7.701 | pass |
| mirror | 33.223 → 27.396 | 52.330 | kernel | 0 / 0.000 / 0 → 0 / 0.000 / 0 | 0 → 0 | 6.976 → 7.818 | pass |
| double | 135.387 → 103.465 | 215.262 | kernel | 0 / 0.000 / 0 → 0 / 0.000 / 0 | 0 → 0 | 6.698 → 7.647 | pass |
| wall-plus | 32.449 → 26.596 | 43.444 | kernel | 0 / 0.000 / 0 → 0 / 0.000 / 0 | 0 → 0 | 7.253 → 8.653 | pass |
| wall-minus | 34.014 → 33.170 | 42.891 | kernel | 0 / 0.000 / 0 → 0 / 0.000 / 0 | 0 → 0 | 8.854 → 9.294 | pass |
| dump | 31.315 → 29.461 | 39.243 | kernel | 0 / 0.000 / 0 → 0 / 0.000 / 0 | 0 → 0 | 7.016 → 7.339 | pass |

8/8 pass.


The terminal bank search places climb strokes from the fine swept stock boundary. A successful peel can expose another wall approach, so the wall finish takes a new reading of remaining stock before completing the closed region. The r base and dump after-paths were also replayed with the final executable and matched the eight-variant receipt.

- e mirror retains 87.847 mm² around (−46.172, 37.828) without a swept start on the climb side. The other main patch is 47.364 mm² at (−41.953, 10.547) and stopped at the 50.130° normal ceiling.
- e wall-plus retains 70.189 mm² at (43.547, 10.828) and 46.688 mm² at (41.766, 37.359) at the same ceiling. The 15.688 mm² shoulder at (61.266, 8.859) reached the 96-visit component limit. Finer approaches and wider straight-wall setbacks were tried. The wider setback trial regressed e mirror from 139.210 to 140.766 mm².
- o mirror retains 81.791 mm² at (−36.234, 9.422) and 72.615 mm² at (−35.953, 38.578). Both stops are at the 50.130° normal ceiling. The finishing allowance is 56.966°.

- o wall-minus regressed by 23.089 mm². The 91.978 mm² patch at (36.984, 38.484) and the 87.223 mm² patch at (37.078, 9.422) stopped at the normal ceiling. The 6.768 mm² corner patch at (61.453, 6.891) used the pocket finishing iteration allowance.
- o dump remains 3.683 mm² above the kernel. The two largest planner patches are 79.699 mm² at (35.672, 9.328) and 71.569 mm² at (36.797, 38.672). Both stopped at the normal ceiling.

[r base comparison](r/base.png) · [r before](r/before.png) · [r after](r/after.png)

## Scope and verification

The existing box wall selection body at current `plan/wavefront/mod.rs:542–644` is byte-identical to `52f45b14`. The call sites at lines 152 and 210 now enter the scheduled retry wrapper at line 645. The separate integration hooks select that retry in the spike driver and apply the capsule proof in the spike linker. The entry seed and chart hooks share the existing coil builder and pass the retry mode. The temporary attribution worktrees were removed.

The final release build passed 36 focused planner tests and 25 evaluator tests, with one existing ignored test in each group. The 32 fresh production kernel coupon reruns reproduced the recorded reach limits. Paths used climb only and single-threaded replay. The added Rust grep found zero hits for `114`, `84`, `104`, `74`, `8.4`, `16.8`, numeric sample-level comparisons and fixed XY arrays. On-floor comparisons use the actual section plane. Scratch drivers and receipts are under `/private/tmp/s5-run26`.

| Source file under `cam/spikes/s5-front/src/` | Added | Removed |
| --- | ---: | ---: |
| `main.rs` | 24 | 0 |
| `plan/motion.rs` | 17 | 1 |
| `plan/wavefront/arrival.rs` | 163 | 2 |
| `plan/wavefront/chart.rs` | 3 | 1 |
| `plan/wavefront/closed.rs` | 19 | 9 |
| `plan/wavefront/closed_corner.rs` | 23 | 3 |
| `plan/wavefront/closed_entry.rs` | 162 | 3 |
| `plan/wavefront/entry_seed.rs` | 1 | 1 |
| `plan/wavefront/mod.rs` | 25 | 3 |
| `plan/wavefront/wedge.rs` | 212 | 3 |

## Thin-floor follow-up

After ordinary wavefront and wall finishing, an enclosed floor-entry sweep is eligible for recovery where the stock side of the bank meets the legal centre boundary in less than one stepover. For a circular sweep the test is radial room from the fitted orbit to the nearest legal wall. For a rail the test uses a one-stepover chord normal to the swept segment toward the stock. Each accepted pass still has to reach live stock, pass geometry and climb checks, and have a certified arrival. Standalone sections use the local cleared bank and independent planar replay. Scheduled sections use committed stock. This trigger uses section geometry and cutter-relative distances.

### Ablation method

The disabled binary removes the single call to `recover_thin_floor`. Both binaries use the same front mode and byte-identical input twins. Arrows show **fallback disabled → enabled**. Times are single-threaded planner wall time. Zero gates include floor-link contact, wrong direction, failed rapid, centre and protected-stock violations, and engagement or allowance violations. X is the same-family crossing count.

The exterior k, l, and q skins have no verified enclosed floor-entry bank, so the fallback emits no moves on them. All 24 after-path arrays are byte-identical across the ablation. The existing l findings are visible in the table.

The new s coupon is built as a circular pocket of radius 1.198 cutter radii with a concentric entry orbit of 0.162 cutter radii. For the base 6 mm tool radius, the resolved lattice at 0.600 mm pitch has nine legal centre sites and zero active sites after entry. With the fallback disabled the direct wall trial measured 51.000° against its 50.130° ceiling and the alternative found no swept approach. The recovered base coil uses 42.0° peak engagement. Every s variant gains horizontal cutting. All remain within the normal ceiling and use 0.000 mm of the 1.25× allowance, or 0.000% of cut length against the 1% limit. Residue remains on the outer annulus.

### k-one-pass-skin

| Variant | Residue, mm² | Zero gates | X | Plan s |
| --- | ---: | --- | ---: | ---: |
| base | 0.000 → 0.000 | 0 → 0 | 0 → 0 | 0.023 → 0.025 |
| rotate | 0.000 → 0.000 | 0 → 0 | 0 → 0 | 0.023 → 0.022 |
| shift | 0.000 → 0.000 | 0 → 0 | 0 → 0 | 0.024 → 0.022 |
| mirror | 0.000 → 0.000 | 0 → 0 | 0 → 0 | 0.023 → 0.023 |
| double | 0.000 → 0.000 | 0 → 0 | 0 → 0 | 0.023 → 0.022 |
| wall-plus | 0.000 → 0.000 | 0 → 0 | 0 → 0 | 0.029 → 0.028 |
| wall-minus | 0.000 → 0.000 | 0 → 0 | 0 → 0 | 0.566 → 0.557 |
| dump | 0.000 → 0.000 | 0 → 0 | 0 → 0 | 0.036 → 0.031 |

### l-asymmetric-skin

| Variant | Residue, mm² | Zero gates | X | Plan s |
| --- | ---: | --- | ---: | ---: |
| base | 0.000 → 0.000 | 0.867 unrecorded over-normal mm both ways | 3 → 3 | 0.520 → 0.545 |
| rotate | 0.000 → 0.000 | 0.867 unrecorded over-normal mm both ways | 3 → 3 | 0.518 → 0.517 |
| shift | 0.000 → 0.000 | 0.867 unrecorded over-normal mm both ways | 3 → 3 | 0.514 → 0.517 |
| mirror | 0.000 → 0.000 | 3 links / 0.954 unrecorded over-normal mm both ways | 3 → 3 | 0.510 → 0.508 |
| double | 0.000 → 0.000 | 1.734 unrecorded over-normal mm both ways | 3 → 3 | 0.517 → 0.520 |
| wall-plus | 0.000 → 0.000 | 0.867 unrecorded over-normal mm both ways | 3 → 3 | 0.513 → 0.511 |
| wall-minus | 0.000 → 0.000 | 0.954 unrecorded over-normal mm both ways | 3 → 3 | 0.502 → 0.507 |
| dump | 0.000 → 0.000 | 0.085 unrecorded over-normal mm both ways | 3 → 3 | 0.534 → 0.538 |

### q-exterior-thin-skin

| Variant | Residue, mm² | Zero gates | X | Plan s |
| --- | ---: | --- | ---: | ---: |
| base | 0.000 → 0.000 | 0 → 0 | 0 → 0 | 0.015 → 0.016 |
| rotate | 0.000 → 0.000 | 0 → 0 | 0 → 0 | 0.016 → 0.016 |
| shift | 0.000 → 0.000 | 0 → 0 | 0 → 0 | 0.015 → 0.015 |
| mirror | 0.000 → 0.000 | 0 → 0 | 0 → 0 | 0.015 → 0.015 |
| double | 0.000 → 0.000 | 0 → 0 | 0 → 0 | 0.015 → 0.015 |
| wall-plus | 0.000 → 0.000 | 0 → 0 | 0 → 0 | 0.016 → 0.016 |
| wall-minus | 0.000 → 0.000 | 0 → 0 | 0 → 0 | 0.016 → 0.015 |
| dump | 0.000 → 0.000 | 0 → 0 | 0 → 0 | 0.013 → 0.013 |

### s-thin-floor-pocket

| Variant | Residue, mm² | Zero gates | X | Plan s | Horizontal cut, mm | Peak, ° | Allowance |
| --- | ---: | --- | ---: | ---: | ---: | ---: | ---: |
| base | 9.809 → 4.280 | 0 → 0 | 0 → 0 | 0.007 → 0.010 | 6.778 | 42.0 | 0.000% |
| rotate | 9.809 → 4.280 | 0 → 0 | 0 → 0 | 0.005 → 0.009 | 6.778 | 42.0 | 0.000% |
| shift | 9.809 → 4.280 | 0 → 0 | 0 → 0 | 0.005 → 0.009 | 6.778 | 42.0 | 0.000% |
| mirror | 9.809 → 4.280 | 0 → 0 | 0 → 0 | 0.005 → 0.009 | 6.778 | 42.0 | 0.000% |
| double | 39.234 → 17.121 | 0 → 0 | 0 → 0 | 0.005 → 0.010 | 13.555 | 42.0 | 0.000% |
| wall-plus | 9.809 → 4.289 | 0 → 0 | 0 → 0 | 0.005 → 0.010 | 6.776 | 42.0 | 0.000% |
| wall-minus | 9.809 → 4.623 | 0 → 0 | 0 → 0 | 0.005 → 0.011 | 6.496 | 42.0 | 0.000% |
| dump | 9.809 → 4.280 | 0 → 0 | 0 → 0 | 0.006 → 0.011 | 6.779 | 42.0 | 0.000% |

The added planner Rust grep has zero matches for the fixture literals, hard-coded level numbers, or coordinate arrays. The s geometry lives in the coupon generator and its generated fixture. The corpus now contains 19 coupons, all using the shared eight-variant driver. Generated coupon pictures stayed in scratch.

## Mold per-level kernel comparison

Each cell lists **kernel → wavefront**. Reachable residue comes from the independent R/64 replay. Cycle and entry times are from posted camcheck. Non-cutting is fed links plus rapids, with entry reported separately. The bold rows identify the three thin floors and two former omission levels.

| Level | Reachable residue (mm²) | Posted cycle (s) | Entry (s) | Non-cutting (s) |
| --- | ---: | ---: | ---: | ---: |
| L0 | 0.000 → 10.978 | 28.538 → 50.829 | 7.791 → 6.350 | 4.643 → 1.108 |
| L1 | 0.000 → 9.193 | 26.510 → 73.616 | 8.596 → 3.384 | 3.578 → 2.683 |
| L2 | 0.000 → 0.000 | 26.940 → 16.478 | 10.228 → 3.487 | 3.694 → 0.645 |
| L3 | 47.294 → 105.214 | 335.918 → 535.149 | 22.721 → 15.722 | 102.265 → 43.861 |
| L4 | 0.000 → 67.157 | 24.712 → 6.840 | 11.862 → 3.333 | 3.382 → 1.432 |
| L5 | 0.000 → 13.482 | 23.828 → 9.367 | 11.865 → 3.785 | 4.570 → 1.610 |
| L6 | 0.000 → 0.000 | 164.438 → 476.271 | 0.000 → 0.000 | 28.678 → 36.750 |
| **L7** | 0.000 → 12.639 | 22.254 → 7.973 | 13.021 → 5.169 | 4.584 → 0.921 |
| L8 | 0.000 → 0.000 | 34.396 → 8.634 | 14.589 → 2.948 | 12.169 → 0.600 |
| L9 | 0.009 → 0.000 | 28.162 → 5.358 | 14.497 → 2.407 | 7.702 → 0.655 |
| **L10** | 0.009 → 2.707 | 21.338 → 3.452 | 15.499 → 1.926 | 3.134 → 0.429 |
| **L11** | 170.886 → 379.723 | 419.056 → 562.080 | 50.181 → 19.651 | 143.595 → 87.797 |
| **L12** | 122.625 → 206.385 | 337.214 → 431.210 | 0.000 → 0.000 | 132.432 → 86.914 |
| L13 | 5.335 → 7.436 | 153.882 → 25.979 | 24.021 → 9.606 | 78.480 → 3.637 |
| **L14** | 3.322 → 3.788 | 36.405 → 13.353 | 23.965 → 7.187 | 7.960 → 2.601 |
| L15 | 0.791 → 0.791 | 26.701 → 12.484 | 26.253 → 7.158 | 0.211 → 2.522 |
| L16 | 0.000 → 0.000 | 0.000 → 0.000 | 0.000 → 0.000 | 0.000 → 0.000 |
| L17 | 0.000 → 0.000 | 10.159 → 37.675 | 0.000 → 0.000 | 1.575 → 7.257 |
| **Total** | 350.271 → 819.492 | 1720.449 → 2276.749 | 255.089 → 92.114 | 542.651 → 281.425 |

Posted horizontal cut lengths were L7 19.755 mm, L10 6.699 mm, L14 19.382 mm. The L10 allowance was 0.000 mm, or 0.000% of its cut length. Production replay reported L11 0 cut and 0 entry omissions, L12 0 cut and 0 entry omissions.

[Kernel L11 machinist view](mold/before.png) · [Run 26 L11 machinist view](mold/after.png)

The production Mold replay passed the posted checks using the generalized planner. The later build changes only the synthetic s coupon geometry. The generalized rule runs on additional eligible Mold banks. The preceding run 26 table remains the historical snapshot.

The held d, f and r paths match their run 26 receipts on all eight variants. The Bracket L0–L6 after-path arrays still match run 25 byte for byte. The Manifold whole schedule leaves 1,142.886 mm² and has zero posted motion violations and zero independent planar contacts. Its posted non-cutting check remains above the kernel at 907.853 s against 844.841 s. The final release build passed 36 focused planner tests and 25 evaluator tests, with one existing ignored test in each group.
