# S5 run 18w coupon audit

## Fixed-wall Poisson replay

The replay uses the run 16 gate order E D C X O V T R M G. Gate X is the run 17 same-family measure. Posted gate O is unmeasured for these isolated coupons. Harmonic-trial rows use the unchanged planner and the same frozen input.

| Coupon / mode | Result | Gates | P95/max ° | Wrong / contact | Cross / rev | Tiny | Fed air | Residue / ideal mm² | Cut mm | Plan s | Evidence |
| --- | --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | --- |
| a-straight-band / wavefront | Pass | P P P P — P P P P P | 45.5/45.5 | 0.000 / 0 | 0 / 0 | 0/0 | 0.0% | 0.000/351.343 | 218.72 | 0.612 | [Machinist view](a-straight-band-fixed-wall.png) |
| a-straight-band / harmonic-trial | FAIL | P P P F — P F F F P | 44.5/52.0 | 0.000 / 0 | 1 / 0 | 5/5 | 8.4% | 44.569/351.343 | 755.05 | 3.570 | [Machinist view](a-straight-band-harmonic.png) |

| Wavefront replay | Solves | Total solve ms | Mean solve ms | Open starts C / tangent / arc / lift | Open ends C / tangent / arc / lift |
| --- | ---: | ---: | ---: | ---: | ---: |
| a-straight-band | 3 | 0.174 | 0.058 | 1 / 3 / 0 / 0 | 1 / 3 / 0 / 0 |

On a, three one-way fronts retreat to tangent exits and the final exact wall pass reaches already-cleared centres at both ends. All 30 at-depth rapid chords passed the independent clearance replay. The source is `s = 0.05 / L²`, where `L` is the maximum of the component's coarse-grid radius about its centroid and the grid pitch. Scaling the coupon and tool together preserves the dimensionless stencil source `s · pitch²`. The solver uses `u = 0` at cleared faces and `u = 1` at wall faces.

## Earlier Neumann replay

Gate order and columns follow [run 16](../run16/coupons.md). Gate X uses the [run 17](../run17/coupons.md) same-family crossing measure. The independent reach raster measures reachable residue. Posted replay is required for gate O.

| Coupon / mode | Result | Gates E D C X O V T R M G | P95/max ° | Wrong / contact | Cross / rev | Tiny | Fed air | Residue / ideal mm² | Cut mm | Plan s | Evidence |
| --- | --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | --- |
| a-straight-band / wavefront | Pass | P P P P — P P P P P | 45.0/45.0 | 0.000 / 0 | 0 / 0 | 0/0 | 0.0% | 0.000/351.343 | 275.48 | 2.761 | [Machinist view](a-straight-band-amended.png) |
| a-straight-band / harmonic-trial | FAIL | P P P F — P F F F P | 44.5/52.0 | 0.000 / 0 | 1 / 0 | 5/5 | 8.4% | 44.569/351.343 | 755.05 | 3.570 | [Machinist view](a-straight-band-harmonic.png) |
| b-convex-band / wavefront | STOP | P P P F — P F P F P | 41.5/50.0 | 0.000 / 0 | 43 / 0 | 20/20 | 0.0% | 0.000/1277.736 | 2207.31 | 3.610 | [Machinist view](b-convex-band-wavefront.png) |
| b-convex-band / harmonic-trial | Pass | P P P P — P P P P P | 40.0/46.5 | 0.000 / 0 | 0 / 0 | 0/14 | 6.1% | 1.195/1277.736 | 1256.02 | 0.299 | [Machinist view](b-convex-band-harmonic.png) |

The table is the primary replay of the resumed candidate. Each wavefront case was also repeated, with identical serialized paths and tags by the run 16 determinism check. The solver timer covers conjugate gradient at 1.5 mm pitch and excludes contour tracing, stock updates and chord certification.

| Coupon / wavefront | Solves per plan | Total solve ms | Mean ms per solve | Plan s |
| --- | ---: | ---: | ---: | ---: |
| a-straight-band | 4 | 0.115–0.164 | 0.029–0.041 | 2.761–3.533 |
| b-convex-band | 39 | 3.521–3.604 | 0.090–0.092 | 3.610–3.839 |

Coupon a emitted four one-way fronts and a final exact wall pass. The independent 0.05 mm travel-margin replay checked 38 at-depth rapid chords with zero failures. The earlier passing checkpoint at `c7ccfa73` took 0.274–0.330 s. The resumed candidate spends 2.510 s of its primary replay in engagement checks while trying alternative levels and endings.

Coupon b follows two closed laps with open fronts. One lap blends from the preceding lap. The 0.05 mm replay checked 362 at-depth rapid chords with zero failures. The evaluator separately reports 33 loaded crossing chords and 11 between-family crossing pairs. [Diagnosis and reproduction](report.md)
