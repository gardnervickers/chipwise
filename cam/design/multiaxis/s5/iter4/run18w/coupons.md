# S5 run 18w coupon audit

## Run 19b re-gate

Coupons a and c pass all eight variants. The remaining stops and Bracket L0–L6 are in the [run 19b report](run19b/report.md). [Full variant table](run19b/coupons.csv)

## Run 19w recheck after termination and wall trimming

### a-straight-band

Every variant runs three one-way offsets and one exact wall pass. Fed geometry agrees by family within 0.242 mm at nominal scale.

| Variant | Result | Gates E D C X O V T R M G | P95/max ° | Wrong / contact | Loaded cross / rev | Tiny | Fed air | Residue / ideal mm² | Cut mm | Plan s | Field solves / mean ms | View |
| --- | --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | --- |
| base | Pass | P P P P — P P P P P | 46.0/46.0 | 0.000 / 0 | 0 / 0 | 0/0 | 0.0% | 0.000/351.343 | 228.39 | 1.686 | 3 / 0.044 | [base](a-straight-band-run19w-trim-base.png) |
| rotate | Match | P P P P — P P P P P | 46.0/46.0 | 0.000 / 0 | 0 / 0 | 0/0 | 0.0% | 0.000/351.343 | 228.39 | 1.746 | 3 / 0.043 | — |
| shift | Match | P P P P — P P P P P | 46.0/46.0 | 0.000 / 0 | 0 / 0 | 0/0 | 0.0% | 0.000/351.343 | 228.39 | 1.810 | 3 / 0.040 | — |
| mirror | Match | P P P P — P P P P P | 46.0/46.0 | 0.000 / 0 | 0 / 0 | 0/0 | 0.0% | 0.000/351.343 | 228.39 | 1.638 | 3 / 0.039 | — |
| double | Match | P P P P — P P P P P | 46.0/46.0 | 0.000 / 0 | 0 / 0 | 0/0 | 0.0% | 0.000/351.343 | 228.39 | 1.895 | 3 / 0.043 | — |
| wall-plus | Match | P P P P — P P P P P | 46.0/46.0 | 0.000 / 0 | 0 / 0 | 0/0 | 0.0% | 0.000/351.343 | 228.39 | 1.625 | 3 / 0.050 | — |
| wall-minus | Match | P P P P — P P P P P | 46.0/46.0 | 0.000 / 0 | 0 / 0 | 0/0 | 0.0% | 0.000/351.343 | 228.39 | 1.802 | 3 / 0.041 | — |
| dump | Match | P P P P — P P P P P | 48.5/48.5 | 0.000 / 0 | 0 / 0 | 0/0 | 0.0% | 0.000/351.343 | 228.55 | 2.449 | 3 / 0.049 | [dump](a-straight-band-run19w-trim-dump.png) |
| harmonic-trial | Fail | P P F P — P F F — P | 46.0/51.0 | 0.000 / 2 | 4 / 0 | 3/3 | 1.3% | 61.594/351.343 | 496.06 | 2.246 | — | [harmonic-trial](a-straight-band-run19w-trim-harmonic-trial.png) |

### b-convex-band

Every variant runs six closed offsets, two one-way offsets and one exact wall lap. The worst bidirectional path difference after applying the fixture symmetry is 1.149 mm at nominal scale. The dump has one diagnostic loaded crossing.

| Variant | Result | Gates E D C X O V T R M G | P95/max ° | Wrong / contact | Loaded cross / rev | Tiny | Fed air | Residue / ideal mm² | Cut mm | Plan s | Field solves / mean ms | View |
| --- | --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | --- |
| base | Pass | P P P P — P P P P P | 42.0/50.5 | 0.000 / 0 | 0 / 0 | 0/0 | 0.0% | 0.105/1277.736 | 1416.67 | 2.478 | 11 / 0.122 | [base](b-convex-band-run19w-trim-base.png) |
| rotate | Match | P P P P — P P P P P | 42.0/50.5 | 0.000 / 0 | 0 / 0 | 0/0 | 0.0% | 0.105/1277.736 | 1416.67 | 2.727 | 11 / 0.138 | — |
| shift | Match | P P P P — P P P P P | 42.0/50.5 | 0.000 / 0 | 0 / 0 | 0/0 | 0.0% | 0.105/1277.736 | 1416.67 | 2.638 | 11 / 0.121 | — |
| mirror | Match | P P P P — P P P P P | 42.5/53.0 | 0.000 / 0 | 0 / 0 | 0/0 | 0.0% | 0.105/1277.736 | 1422.67 | 3.393 | 11 / 0.143 | — |
| double | Match | P P P P — P P P P P | 42.0/50.5 | 0.000 / 0 | 0 / 0 | 0/0 | 0.0% | 0.105/1277.736 | 1416.67 | 2.992 | 11 / 0.156 | — |
| wall-plus | Match | P P P P — P P P P P | 42.0/50.5 | 0.000 / 0 | 0 / 0 | 0/0 | 0.0% | 0.070/1277.701 | 1416.67 | 2.596 | 11 / 0.132 | — |
| wall-minus | Match | P P P P — P P P P P | 42.0/50.5 | 0.000 / 0 | 0 / 0 | 0/0 | 0.0% | 0.141/1277.771 | 1416.67 | 2.377 | 11 / 0.133 | — |
| dump | Match | P P P P — P P P P P | 42.5/54.0 | 0.000 / 0 | 1 / 0 | 0/0 | 0.0% | 0.132/1277.446 | 1422.41 | 2.575 | 12 / 0.120 | [dump](b-convex-band-run19w-trim-dump.png) |
| harmonic-trial | Fail | P P P P — P F P — P | 40.0/47.0 | 0.000 / 0 | 0 / 0 | 14/14 | 6.1% | 1.195/1277.736 | 1255.39 | 0.477 | — | [harmonic-trial](b-convex-band-run19w-trim-harmonic-trial.png) |

### c-round-pocket

All eight paths are continuous from the helix, with eleven analytic coils, five field laps and one exact wall lap. The dump uses a gradual tangential blend into the final wall when the direct continuation fails the normal engagement ceiling. After matching by family, its fed geometry is within 0.101 mm of the base. The refined field pitch is 0.600 mm.

| Variant | Result | Gates E D C X O V T R M G | P95/max ° | Wrong / contact | Loaded cross / rev | Tiny | Fed air | Residue / ideal mm² | Cut mm | Plan s | Field solves / mean ms | View |
| --- | --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | --- |
| base | Pass | P P P P — P P P P P | 44.5/49.5 | 0.000 / 0 | 0 / 0 | 0/0 | 0.0% | 0.141/907.453 | 579.73 | 0.356 | 5 / 0.220 | [base](c-round-pocket-run19w-trim-base.png) |
| rotate | Match | P P P P — P P P P P | 44.5/49.5 | 0.000 / 0 | 0 / 0 | 0/0 | 0.0% | 0.141/907.453 | 579.73 | 0.405 | 5 / 0.255 | — |
| shift | Match | P P P P — P P P P P | 44.5/49.5 | 0.000 / 0 | 0 / 0 | 0/0 | 0.0% | 0.141/907.453 | 579.73 | 0.409 | 5 / 0.282 | — |
| mirror | Match | P P P P — P P P P P | 44.5/49.5 | 0.000 / 0 | 0 / 0 | 0/0 | 0.0% | 0.141/907.453 | 579.73 | 0.341 | 5 / 0.239 | — |
| double | Match | P P P P — P P P P P | 44.5/49.5 | 0.000 / 0 | 0 / 0 | 0/0 | 0.0% | 0.141/907.453 | 579.73 | 0.338 | 5 / 0.214 | — |
| wall-plus | Match | P P P P — P P P P P | 44.5/49.5 | 0.000 / 0 | 0 / 0 | 0/0 | 0.0% | 0.000/907.312 | 579.73 | 0.404 | 5 / 0.238 | — |
| wall-minus | Match | P P P P — P P P P P | 44.5/49.5 | 0.000 / 0 | 0 / 0 | 0/0 | 0.0% | 0.211/907.523 | 579.73 | 0.328 | 5 / 0.253 | — |
| dump | Match | P P P P — P P P P P | 44.5/47.0 | 0.000 / 0 | 0 / 0 | 0/0 | 0.0% | 0.123/907.734 | 580.34 | 0.353 | 5 / 0.233 | [dump](c-round-pocket-run19w-trim-dump.png) |
| harmonic-trial | Pass | P P P P — P P P — P | 43.0/49.0 | 0.000 / 0 | 0 / 0 | 0/0 | 0.0% | 2.531/907.453 | 712.81 | 0.244 | — | [harmonic-trial](c-round-pocket-run19w-trim-harmonic-trial.png) |

### n-short-side-band

All variants return. The base and six variants have two same-family crossings. The dump has ten, exceeds the residue limit and changes the pass-family histogram. The tiny-move gate also fails. Cut lengths and areas are normalized for double.

| Variant | Gates E D C X O V T R M G | P95/max ° | Wrong / contact | Same-family / loaded / reversal | Tiny | Fed air | Residue / ideal mm² | Cut mm | Plan s | Field solves / mean ms | View |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | --- |
| base | P P P F — P F P — P | 46.0/50.0 | 0.000 / 0 | 2 / 1 / 0 | 6 | 0.6% | 0.000/1528.506 | 1029.47 | 5.996 | 8 / 0.122 | [base](n-short-side-band-run19w-stop-base.png) |
| rotate | P P P F — P F P — P | 46.0/50.0 | 0.000 / 0 | 2 / 1 / 0 | 6 | 0.6% | 0.000/1528.506 | 1029.47 | 5.835 | 8 / 0.131 | — |
| shift | P P P F — P F P — P | 46.0/50.0 | 0.000 / 0 | 2 / 1 / 0 | 6 | 0.6% | 0.000/1528.506 | 1029.47 | 5.756 | 8 / 0.129 | — |
| mirror | P P P F — P F P — P | 46.0/50.0 | 0.000 / 0 | 2 / 1 / 0 | 6 | 0.6% | 0.000/1528.506 | 1029.47 | 5.817 | 8 / 0.126 | — |
| double | P P P F — P F P — P | 46.0/50.0 | 0.000 / 0 | 2 / 1 / 0 | 6 | 0.6% | 0.000/1528.506 | 1029.47 | 4.411 | 8 / 0.100 | — |
| wall-plus | P P P F — P F P — P | 46.0/50.0 | 0.000 / 0 | 2 / 1 / 0 | 6 | 0.6% | 0.000/1528.506 | 1029.47 | 3.881 | 8 / 0.106 | — |
| wall-minus | P P P F — P F P — P | 46.0/50.0 | 0.000 / 0 | 2 / 1 / 0 | 6 | 0.6% | 0.000/1528.506 | 1029.47 | 3.496 | 8 / 0.100 | — |
| dump | P P P F — P F F — P | 45.5/49.5 | 0.000 / 0 | 10 / 2 / 0 | 8 | 0.6% | 23.599/1528.506 | 1488.10 | 2.940 | 24 / 0.051 | [dump](n-short-side-band-run19w-stop-dump.png) |
| harmonic-trial | P P P P — P F P — P | 44.5/45.5 | 0.000 / 0 | 0 / 0 / 0 | 3 | 0.0% | 0.281/1528.506 | 1134.19 | 0.319 | — | [harmonic-trial](n-short-side-band-run19w-stop-harmonic-trial.png) |

## Run 19w eight-variant gate

### a-straight-band

Every variant emits three one-way offsets and one wall pass, with zero reachable residue and zero same-family crossings. Normalized cut length is 228.245 mm on the base and 228.409 mm on the production dump. Inverse-transformed fed geometry agrees by pass family within 0.242 mm at a 1.5 mm field pitch. The dump previously took a fourth field pass because the final wall-strip screen used half a stock cell of slack for an active bank detected on the coarser field grid. The screen now uses half a field cell and leaves the wall chord certificate at the normal engagement ceiling. The dump wall peaks at 48.5° in the independent replay.

| Coupon / mode | Result | Gates E D C X O V T R M G | P95/max ° | Wrong / contact | Loaded cross / rev | Tiny | Fed air | Residue / ideal mm² | Cut mm | Plan s | View |
| --- | --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | --- |
| a-straight-band / wavefront base | Pass | P P P P — P P P P P | 46.0/46.0 | 0.000 / 0 | 0 / 0 | 0/0 | 0.0% | 0.000/351.343 | 228.25 | 1.544 | [base](a-straight-band-run19w-base.png) |
| a-straight-band / wavefront rotate | Match | P P P P — P P P P P | 46.0/46.0 | 0.000 / 0 | 0 / 0 | 0/0 | 0.0% | 0.000/351.343 | 228.25 | 1.558 | [rotate](a-straight-band-run19w-rotate.png) |
| a-straight-band / wavefront shift | Match | P P P P — P P P P P | 46.0/46.0 | 0.000 / 0 | 0 / 0 | 0/0 | 0.0% | 0.000/351.343 | 228.25 | 1.529 | [shift](a-straight-band-run19w-shift.png) |
| a-straight-band / wavefront mirror | Match | P P P P — P P P P P | 46.0/46.0 | 0.000 / 0 | 0 / 0 | 0/0 | 0.0% | 0.000/351.343 | 228.25 | 1.686 | [mirror](a-straight-band-run19w-mirror.png) |
| a-straight-band / wavefront double | Match | P P P P — P P P P P | 46.0/46.0 | 0.000 / 0 | 0 / 0 | 0/0 | 0.0% | 0.000/351.343 | 228.25 | 1.781 | [double](a-straight-band-run19w-double.png) |
| a-straight-band / wavefront wall-plus | Match | P P P P — P P P P P | 46.0/46.0 | 0.000 / 0 | 0 / 0 | 0/0 | 0.0% | 0.000/351.343 | 228.25 | 2.081 | [wall-plus](a-straight-band-run19w-wall-plus.png) |
| a-straight-band / wavefront wall-minus | Match | P P P P — P P P P P | 46.0/46.0 | 0.000 / 0 | 0 / 0 | 0/0 | 0.0% | 0.000/351.343 | 228.25 | 2.178 | [wall-minus](a-straight-band-run19w-wall-minus.png) |
| a-straight-band / wavefront dump | Match | P P P P — P P P P P | 48.5/48.5 | 0.000 / 0 | 0 / 0 | 0/0 | 0.0% | 0.000/351.343 | 228.41 | 2.043 | [dump](a-straight-band-run19w-dump.png) |
| a-straight-band / harmonic-trial base | Fail | P P F P — P F F F P | 46.0/51.0 | 0.000 / 2 | 4 / 0 | 3/3 | 1.3% | 61.594/351.343 | 496.06 | 1.922 | [harmonic](a-straight-band-run19w-harmonic.png) |

| Wavefront replay | Solves | Total solve ms | Mean solve ms | Open starts C / tangent / arc / lift | Open ends C / tangent / arc / lift |
| --- | ---: | ---: | ---: | ---: | ---: |
| a-straight-band / base | 3 | 0.128 | 0.043 | 1 / 3 / 0 / 0 | 1 / 3 / 0 / 0 |
| a-straight-band / rotate | 3 | 0.134 | 0.045 | 1 / 3 / 0 / 0 | 1 / 3 / 0 / 0 |
| a-straight-band / shift | 3 | 0.132 | 0.044 | 1 / 3 / 0 / 0 | 1 / 3 / 0 / 0 |
| a-straight-band / mirror | 3 | 0.125 | 0.042 | 1 / 3 / 0 / 0 | 1 / 3 / 0 / 0 |
| a-straight-band / double | 3 | 0.120 | 0.040 | 1 / 3 / 0 / 0 | 1 / 3 / 0 / 0 |
| a-straight-band / wall-plus | 3 | 0.147 | 0.049 | 1 / 3 / 0 / 0 | 1 / 3 / 0 / 0 |
| a-straight-band / wall-minus | 3 | 0.170 | 0.057 | 1 / 3 / 0 / 0 | 1 / 3 / 0 / 0 |
| a-straight-band / dump | 3 | 0.130 | 0.043 | 1 / 3 / 0 / 0 | 1 / 3 / 0 / 0 |

### b-convex-band

All eight variants emit six closed offsets, two one-way offsets and one wall lap. The independent reach raster leaves 0.070–0.141 mm² at nominal scale, and every same-family crossing count is zero. The dump differs from the base by at most 1.183 mm by fed pass family after a half turn about the coupon centre, within the 1.5 mm field pitch. The two reflected open crescents have P95 point-to-opposite-path distance of 0.80 mm on the base and 1.01 mm on the dump. Their endpoint maxima are 1.36 and 1.58 mm.

On the dump wall, the independent replay measured 0.950 mm above the normal limit between adjoining planning samples already marked for finishing. The wall certificate had admitted the entire lap under the finishing ceiling. The planner now records contiguous finishing runs across intervening loaded chords within one contour station and reapplies the existing 1% budget. The dump records 5.780 mm, 0.41% of cut length. Independent replay reports zero unrecorded over-limit cutting and zero finishing-limit violations.

| Coupon / mode | Result | Gates E D C X O V T R M G | P95/max ° | Wrong / contact | Loaded cross / rev | Tiny | Fed air | Residue / ideal mm² | Cut mm | Plan s | View |
| --- | --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | --- |
| b-convex-band / wavefront base | Pass | P P P P — P P P P P | 42.0/50.5 | 0.000 / 0 | 0 / 0 | 0/0 | 0.0% | 0.105/1277.736 | 1417.96 | 2.883 | [base](b-convex-band-run19w-base.png) |
| b-convex-band / wavefront rotate | Match | P P P P — P P P P P | 42.0/50.5 | 0.000 / 0 | 0 / 0 | 0/0 | 0.0% | 0.105/1277.736 | 1417.96 | 2.403 | [rotate](b-convex-band-run19w-rotate.png) |
| b-convex-band / wavefront shift | Match | P P P P — P P P P P | 42.0/50.5 | 0.000 / 0 | 0 / 0 | 0/0 | 0.0% | 0.105/1277.736 | 1417.96 | 3.388 | [shift](b-convex-band-run19w-shift.png) |
| b-convex-band / wavefront mirror | Match | P P P P — P P P P P | 42.5/53.0 | 0.000 / 0 | 1 / 0 | 0/0 | 0.0% | 0.105/1277.736 | 1424.02 | 5.843 | [mirror](b-convex-band-run19w-mirror.png) |
| b-convex-band / wavefront double | Match | P P P P — P P P P P | 42.0/50.5 | 0.000 / 0 | 0 / 0 | 0/0 | 0.0% | 0.105/1277.736 | 1417.96 | 4.420 | [double](b-convex-band-run19w-double.png) |
| b-convex-band / wavefront wall-plus | Match | P P P P — P P P P P | 42.0/50.5 | 0.000 / 0 | 0 / 0 | 0/0 | 0.0% | 0.070/1277.701 | 1417.96 | 3.578 | [wall-plus](b-convex-band-run19w-wall-plus.png) |
| b-convex-band / wavefront wall-minus | Match | P P P P — P P P P P | 42.0/50.5 | 0.000 / 0 | 0 / 0 | 0/0 | 0.0% | 0.141/1277.771 | 1417.96 | 3.714 | [wall-minus](b-convex-band-run19w-wall-minus.png) |
| b-convex-band / wavefront dump | Match | P P P P — P P P P P | 42.5/54.0 | 0.000 / 0 | 1 / 0 | 0/0 | 0.0% | 0.132/1277.446 | 1422.68 | 5.368 | [dump](b-convex-band-run19w-dump.png) |
| b-convex-band / harmonic-trial base | Pass | P P P P — P P P P P | 40.0/47.0 | 0.000 / 0 | 0 / 0 | 0/14 | 6.1% | 1.195/1277.736 | 1255.39 | 0.572 | [harmonic](b-convex-band-run19w-harmonic.png) |

| Wavefront replay | Solves | Total solve ms | Mean solve ms | Open starts C / tangent / arc / lift | Open ends C / tangent / arc / lift |
| --- | ---: | ---: | ---: | ---: | ---: |
| b-convex-band / base | 11 | 1.894 | 0.172 | 0 / 2 / 0 / 0 | 0 / 2 / 0 / 0 |
| b-convex-band / rotate | 11 | 1.739 | 0.158 | 0 / 2 / 0 / 0 | 0 / 2 / 0 / 0 |
| b-convex-band / shift | 11 | 2.186 | 0.199 | 0 / 2 / 0 / 0 | 0 / 2 / 0 / 0 |
| b-convex-band / mirror | 11 | 2.122 | 0.193 | 0 / 2 / 0 / 0 | 0 / 2 / 0 / 0 |
| b-convex-band / double | 11 | 2.127 | 0.193 | 0 / 2 / 0 / 0 | 0 / 2 / 0 / 0 |
| b-convex-band / wall-plus | 11 | 2.049 | 0.186 | 0 / 2 / 0 / 0 | 0 / 2 / 0 / 0 |
| b-convex-band / wall-minus | 11 | 2.104 | 0.191 | 0 / 2 / 0 / 0 | 0 / 2 / 0 / 0 |
| b-convex-band / dump | 12 | 2.212 | 0.184 | 0 / 2 / 0 / 0 | 0 / 2 / 0 / 0 |

## Dump-wall tolerance

### a-straight-band

The base, rotate and mirror pass, along with the rebuilt walls at R and R − 1 µm.

| Coupon / mode | Result | Gates E D C X O V T R M G | P95/max ° | Wrong / contact | Loaded cross / rev | Tiny | Fed air | Residue / ideal mm² | Cut mm | Plan s | View |
| --- | --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | --- |
| a-straight-band / wavefront base | Pass | P P P P — P P P P P | 46.0/46.0 | 0.000 / 0 | 0 / 0 | 0/0 | 0.0% | 0.000/351.343 | 228.25 | 3.984 | [base](a-straight-band-dump-walls-base.png) |
| a-straight-band / wavefront rotate | Match | P P P P — P P P P P | 46.0/46.0 | 0.000 / 0 | 0 / 0 | 0/0 | 0.0% | 0.000/351.343 | 228.25 | 2.256 | [rotate](a-straight-band-dump-walls-rotate.png) |
| a-straight-band / wavefront mirror | Match | P P P P — P P P P P | 46.0/46.0 | 0.000 / 0 | 0 / 0 | 0/0 | 0.0% | 0.000/351.343 | 228.25 | 2.483 | [mirror](a-straight-band-dump-walls-mirror.png) |
| a-straight-band / wavefront wall-zero | Match | P P P P — P P P P P | 46.0/46.0 | 0.000 / 0 | 0 / 0 | 0/0 | 0.0% | 0.000/351.343 | 228.25 | 2.327 | [wall-zero](a-straight-band-dump-walls-wall-zero.png) |
| a-straight-band / wavefront wall-under | Match | P P P P — P P P P P | 46.0/46.0 | 0.000 / 0 | 0 / 0 | 0/0 | 0.0% | 0.000/351.343 | 228.25 | 3.453 | [wall-under](a-straight-band-dump-walls-wall-under.png) |
| a-straight-band / harmonic-trial base | Fail | P P F P — P F F F P | 46.0/51.0 | 0.000 / 2 | 4 / 0 | 3/3 | 1.3% | 61.594/351.343 | 496.06 | 2.600 | [harmonic](a-straight-band-dump-walls-harmonic.png) |

| Wavefront replay | Solves | Total solve ms | Mean solve ms | Open starts C / tangent / arc / lift | Open ends C / tangent / arc / lift |
| --- | ---: | ---: | ---: | ---: | ---: |
| a-straight-band / base | 3 | 0.208 | 0.069 | 1 / 3 / 0 / 0 | 1 / 3 / 0 / 0 |
| a-straight-band / rotate | 3 | 0.168 | 0.056 | 1 / 3 / 0 / 0 | 1 / 3 / 0 / 0 |
| a-straight-band / mirror | 3 | 0.188 | 0.063 | 1 / 3 / 0 / 0 | 1 / 3 / 0 / 0 |
| a-straight-band / wall-zero | 3 | 0.168 | 0.056 | 1 / 3 / 0 / 0 | 1 / 3 / 0 / 0 |
| a-straight-band / wall-under | 3 | 0.173 | 0.058 | 1 / 3 / 0 / 0 | 1 / 3 / 0 / 0 |

Each variant cuts three one-way fronts and one wall pass with zero reachable residue. The rotation, reflection after applying the band’s symmetry, and both wall variants agree in fed geometry to within the 0.0125 mm sampling bound. The field pitch is 1.5 mm.

## Verified through the round pocket

Run 18 grades the base and both twins. Gate X counts proper same-family intersections. Loaded crossings stay in the diagnostic column alongside reversals. Gate O requires a posted operation. The band paths and tags match the previous candidate byte for byte, so their earlier twin pictures still show the emitted geometry.

| Coupon / mode | Result | Gates E D C X O V T R M G | P95/max ° | Wrong / contact | Loaded cross / rev | Tiny | Fed air | Residue / ideal mm² | Cut mm | Plan s | Evidence |
| --- | --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | --- |
| a-straight-band / wavefront base | Pass | P P P P — P P P P P | 46.0/46.0 | 0.000 / 0 | 0 / 0 | 0/0 | 0.0% | 0.000/351.343 | 228.25 | 6.223 | [base](a-straight-band-wall-laps-base.png) |
| a-straight-band / wavefront rotate | Match | P P P P — P P P P P | 46.0/46.0 | 0.000 / 0 | 0 / 0 | 0/0 | 0.0% | 0.000/351.343 | 228.25 | 5.947 | [rotate](a-straight-band-spiral-recheck-rotate.png) |
| a-straight-band / wavefront mirror | Match | P P P P — P P P P P | 46.0/46.0 | 0.000 / 0 | 0 / 0 | 0/0 | 0.0% | 0.000/351.343 | 228.25 | 5.418 | [mirror](a-straight-band-spiral-recheck-mirror.png) |
| a-straight-band / harmonic-trial base | Fail | P P F P — P F F F P | 46.0/51.0 | 0.000 / 2 | 4 / 0 | 3/3 | 1.3% | 61.594/351.343 | 496.06 | 3.930 | [harmonic](a-straight-band-wall-laps-harmonic.png) |
| b-convex-band / wavefront base | Pass | P P P P — P P P P P | 42.0/50.0 | 0.000 / 0 | 0 / 0 | 0/0 | 0.0% | 0.000/1277.736 | 1417.22 | 9.464 | [base](b-convex-band-wall-laps-base.png) |
| b-convex-band / wavefront rotate | Match | P P P P — P P P P P | 42.0/50.0 | 0.000 / 0 | 0 / 0 | 0/0 | 0.0% | 0.000/1277.736 | 1417.22 | 9.789 | [rotate](b-convex-band-twin-gate-rotate.png) |
| b-convex-band / wavefront mirror | Match | P P P P — P P P P P | 42.0/49.0 | 0.000 / 0 | 1 / 0 | 0/0 | 0.0% | 0.000/1277.736 | 1413.12 | 5.263 | [mirror](b-convex-band-twin-gate-mirror.png) |
| b-convex-band / harmonic-trial base | Pass | P P P P — P P P P P | 40.0/47.0 | 0.000 / 0 | 0 / 0 | 0/14 | 6.1% | 1.195/1277.736 | 1255.39 | 0.468 | [harmonic](b-convex-band-wall-laps-harmonic.png) |
| c-round-pocket / wavefront base | Pass | P P P P — P P P P P | 44.5/49.0 | 0.000 / 0 | 0 / 0 | 0/0 | 0.0% | 0.000/907.453 | 572.69 | 0.549 | [base](c-round-pocket-wall-laps-base.png) |
| c-round-pocket / wavefront rotate | Match | P P P P — P P P P P | 44.5/49.0 | 0.000 / 0 | 0 / 0 | 0/0 | 0.0% | 0.000/907.453 | 572.69 | 0.668 | [rotate](c-round-pocket-wall-laps-rotate.png) |
| c-round-pocket / wavefront mirror | Match | P P P P — P P P P P | 44.5/49.0 | 0.000 / 0 | 0 / 0 | 0/0 | 0.0% | 0.000/907.453 | 572.69 | 0.593 | [mirror](c-round-pocket-wall-laps-mirror.png) |
| c-round-pocket / harmonic-trial base | Pass | P P P P — P P P P P | 43.0/49.0 | 0.000 / 0 | 0 / 0 | 0/0 | 0.0% | 2.531/907.453 | 705.26 | 0.420 | [harmonic](c-round-pocket-wall-laps-harmonic.png) |

| Wavefront replay | Solves | Total solve ms | Mean solve ms | Open starts C / tangent / arc / lift | Open ends C / tangent / arc / lift |
| --- | ---: | ---: | ---: | ---: | ---: |
| a-straight-band / base | 3 | 0.183 | 0.061 | 1 / 3 / 0 / 0 | 1 / 3 / 0 / 0 |
| a-straight-band / rotate | 3 | 0.177 | 0.059 | 1 / 3 / 0 / 0 | 1 / 3 / 0 / 0 |
| a-straight-band / mirror | 3 | 0.181 | 0.060 | 1 / 3 / 0 / 0 | 1 / 3 / 0 / 0 |
| b-convex-band / base | 11 | 1.881 | 0.171 | 0 / 2 / 0 / 0 | 0 / 2 / 0 / 0 |
| b-convex-band / rotate | 11 | 1.892 | 0.172 | 0 / 2 / 0 / 0 | 0 / 2 / 0 / 0 |
| b-convex-band / mirror | 10 | 1.849 | 0.185 | 0 / 2 / 0 / 0 | 0 / 2 / 0 / 0 |
| c-round-pocket / base | 6 | 1.603 | 0.267 | 0 / 0 / 0 / 0 | 0 / 0 / 0 / 0 |
| c-round-pocket / rotate | 6 | 1.666 | 0.278 | 0 / 0 / 0 / 0 | 0 / 0 / 0 / 0 |
| c-round-pocket / mirror | 6 | 1.616 | 0.269 | 0 / 0 / 0 / 0 | 0 / 0 / 0 / 0 |

The plan times are release wall-clock measurements on the shared host. A focused test build overlapped some band measurements. The solve timer covers conjugate gradient. Each round-pocket replay reuses all 432 entry chords and cuts 11 analytic coils, five connected field laps and one exact wall lap. All three use the normal engagement limit throughout. Their six solves include one search on a small active fragment subsequently swept by the exact wall lap. No reachable-stock gap persists in the final replay.

The straight-band twins have equal family counts and match within 0.000001 mm after accounting for coupon symmetry. The convex-band twins keep six offset rings, two one-way offsets and one exact wall pass. Its mirror cut is 0.29% shorter and its per-family distance bound is 0.612 mm at a 1.5 mm field pitch. Their between-family crossing counts are 4, 4 and 5 in base, rotate and mirror order. The round-pocket twins have identical family and motion-kind sequences. The 1,570 poses match within 1.3 × 10⁻¹⁴ mm after inverse rotation and within 2.5 × 10⁻⁷ mm after inverse reflection and the coupon’s own centreline reflection. [Diagnosis and reproduction](report.md#closed-laps-through-the-round-pocket)

## Band rechecks after the entry spiral

Gate order follows [run 16](../run16/coupons.md). Gate X uses the same-family count from [run 17](../run17/coupons.md). The Cross column keeps run 16's loaded crossing diagnostic. A dash in O indicates that posted replay was unavailable for the isolated coupon.

| Coupon / mode | Result | Gates E D C X O V T R M G | P95/max ° | Wrong / contact | Loaded cross / rev | Tiny | Fed air | Residue / ideal mm² | Cut mm | Plan s | Evidence |
| --- | --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | --- |
| a-straight-band / wavefront base | Pass | P P P P — P P P P P | 46.0/46.0 | 0.000 / 0 | 0 / 0 | 0/0 | 0.0% | 0.000/351.343 | 228.25 | 1.753 | [Base](a-straight-band-spiral-recheck-base.png) |
| a-straight-band / wavefront rotate | Match | P P P P — P P P P P | 46.0/46.5 | 0.000 / 0 | 0 / 0 | 0/0 | 0.0% | 0.000/350.007 | 228.25 | 1.624 | [Rotate](a-straight-band-spiral-recheck-rotate.png) |
| a-straight-band / wavefront mirror | Match | P P P P — P P P P P | 46.0/46.0 | 0.000 / 0 | 0 / 0 | 0/0 | 0.0% | 0.000/351.343 | 228.25 | 1.588 | [Mirror](a-straight-band-spiral-recheck-mirror.png) |
| a-straight-band / harmonic-trial base | Fail | P P P P — P F F F P | 44.5/52.0 | 0.000 / 0 | 1 / 0 | 5/5 | 8.4% | 44.569/351.343 | 755.05 | 1.809 | [Harmonic](a-straight-band-harmonic.png) |
| b-convex-band / wavefront base | Pass | P P P P — P P P P P | 42.0/50.0 | 0.000 / 0 | 0 / 0 | 0/0 | 0.0% | 0.000/1277.736 | 1417.22 | 2.092 | [Base](b-convex-band-twin-gate-base.png) |
| b-convex-band / wavefront rotate | Match | P P P P — P P P P P | 42.0/49.5 | 0.000 / 0 | 1 / 0 | 0/0 | 0.0% | 0.000/1276.383 | 1417.22 | 2.134 | [Rotate](b-convex-band-twin-gate-rotate.png) |
| b-convex-band / wavefront mirror | Match | P P P P — P P P P P | 42.0/49.0 | 0.000 / 0 | 2 / 0 | 0/0 | 0.0% | 0.000/1277.736 | 1413.12 | 2.395 | [Mirror](b-convex-band-twin-gate-mirror.png) |
| b-convex-band / harmonic-trial base | Pass | P P P P — P P P P P | 40.0/46.5 | 0.000 / 0 | 0 / 0 | 0/14 | 6.1% | 1.195/1277.736 | 1256.02 | 0.304 | [Harmonic](b-convex-band-harmonic.png) |

| Wavefront replay | Solves | Total solve ms | Mean solve ms | Open starts C / tangent / arc / lift | Open ends C / tangent / arc / lift |
| --- | ---: | ---: | ---: | ---: | ---: |
| a-straight-band / base | 3 | 0.118 | 0.039 | 1 / 3 / 0 / 0 | 1 / 3 / 0 / 0 |
| a-straight-band / rotate | 3 | 0.118 | 0.039 | 1 / 3 / 0 / 0 | 1 / 3 / 0 / 0 |
| a-straight-band / mirror | 3 | 0.130 | 0.043 | 1 / 3 / 0 / 0 | 1 / 3 / 0 / 0 |
| b-convex-band / base | 11 | 1.729 | 0.157 | 0 / 2 / 0 / 0 | 0 / 2 / 0 / 0 |
| b-convex-band / rotate | 11 | 1.422 | 0.129 | 0 / 2 / 0 / 0 | 0 / 2 / 0 / 0 |
| b-convex-band / mirror | 10 | 1.316 | 0.132 | 0 / 2 / 0 / 0 | 0 / 2 / 0 / 0 |

Each of the six plans matches its preceding candidate byte for byte on paths and annotations under the run 16 determinism check. The same-family count is zero in all six. Cross-family counts on a are 0 / 0 / 0 and on b are 4 / 4 / 5 in base, rotate and mirror order. The prior b pictures therefore apply to these replays. [Congruence and convex-band symmetry](report.md#convex-band-diagnosis)

## Round-pocket spiral gate

| Coupon / mode | Result | Gates E D C X O V T R M G | P95/max ° | Wrong / contact | Loaded cross / rev | Tiny | Fed air | Residue / ideal mm² | Cut mm | Plan s | Evidence |
| --- | --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | --- |
| c-round-pocket / wavefront base | Stop | P P P F — F P F F P | 44.5/47.0 | 0.000 / 0 | 3 / 20 | 0/0 | 0.0% | 144.070/907.453 | 635.70 | 1.039 | [Base](c-round-pocket-entry-spiral-base.png) |
| c-round-pocket / wavefront rotate | Match / fail | P P P F — F P F F P | 44.0/47.0 | 0.000 / 0 | 3 / 20 | 0/0 | 0.0% | 144.044/907.541 | 635.70 | 1.153 | [Rotate](c-round-pocket-entry-spiral-rotate.png) |
| c-round-pocket / wavefront mirror | Match / fail | P P P F — F P F F P | 44.5/47.0 | 0.000 / 0 | 3 / 20 | 0/0 | 0.0% | 144.070/907.453 | 635.70 | 1.132 | [Mirror](c-round-pocket-entry-spiral-mirror.png) |
| c-round-pocket / harmonic-trial base | Fail | P P P F — F F F F P | 34.0/47.0 | 0.000 / 0 | 60 / 20 | 40/40 | 47.0% | 729.615/907.453 | 77.94 | 0.268 | [Harmonic](c-round-pocket-harmonic.png) |

| Wavefront replay | Solves | Total solve ms | Mean solve ms | Open starts C / tangent / arc / lift | Open ends C / tangent / arc / lift |
| --- | ---: | ---: | ---: | ---: | ---: |
| c-round-pocket / base | 20 | 0.231 | 0.0115 | 0 / 2 / 0 / 0 | 0 / 2 / 0 / 0 |
| c-round-pocket / rotate | 20 | 0.255 | 0.0128 | 0 / 2 / 0 / 0 | 0 / 2 / 0 / 0 |
| c-round-pocket / mirror | 20 | 0.250 | 0.0125 | 0 / 2 / 0 / 0 | 0 / 2 / 0 / 0 |

All three wavefront cases replay 432 entry chords and emit 11 spiral tags, seven offset rings and three one-way offset tags. Each has three same-family and four cross-family crossing pairs. The harmonic case has 64 same-family and 34 cross-family pairs. The solve timer measures CG and excludes startup, tracing, stock updates and certification. The initial floor lap joins the spiral and the tiny-move count falls to zero. [Stop diagnosis](report.md#round-pocket-stop-after-the-analytic-spiral)

## Round-pocket entry replay

| Coupon / mode | Result | Gates E D C X O V T R M G | P95/max ° | Wrong / contact | Loaded cross / rev | Tiny | Fed air | Residue / ideal mm² | Cut mm | Plan s | Evidence |
| --- | --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | --- |
| c-round-pocket / wavefront base | STOP | — — P P — P F F F P | — | 0.000 / 0 | 0 / 0 | 1/1 | 0.0% | 744.539/907.453 | 0.00 | 0.077 | [Entry replay](c-round-pocket-entry-replay.png) |
| c-round-pocket / wavefront rotate | Fail | — — P P — P F F F P | — | 0.000 / 0 | 0 / 0 | 1/1 | 0.0% | 744.750/907.541 | 0.00 | 0.072 | [Diagnosis](report.md#round-pocket-diagnosis) |
| c-round-pocket / wavefront mirror | Fail | — — P P — P F F F P | — | 0.000 / 0 | 0 / 0 | 1/1 | 0.0% | 744.539/907.453 | 0.00 | 0.072 | [Diagnosis](report.md#round-pocket-diagnosis) |
| c-round-pocket / harmonic-trial base | Fail | P P P F — F F F F P | 34.0/47.0 | 0.000 / 0 | 60 / 20 | 40/40 | 47.0% | 729.615/907.453 | 77.94 | 0.265 | [Harmonic](c-round-pocket-harmonic.png) |

All three wavefront cases replay 432 entry chords, then record a gap. The final 7.55 mm floor lap of the source entry accounts for the tiny fed run. Each case measures zero same-family and between-family crossings. The harmonic replay measures 64 same-family and 34 between-family crossings.

| Wavefront variant | Solves | Mean solve ms | Open starts C / tangent / arc / lift | Open ends C / tangent / arc / lift |
| --- | ---: | ---: | ---: | ---: |
| c-round-pocket / base | 1 | 0.032 | 0 / 0 / 0 / 0 | 0 / 0 / 0 / 0 |
| c-round-pocket / rotate | 1 | 0.028 | 0 / 0 / 0 / 0 | 0 / 0 / 0 / 0 |
| c-round-pocket / mirror | 1 | 0.028 | 0 / 0 / 0 / 0 | 0 / 0 / 0 / 0 |

The entry-only candidate reproduced the earlier straight- and convex-band paths and annotations byte for byte. The straight-band replay took 1.763–1.942 s with three solves at 0.042–0.059 ms per solve. The convex-band replay took 2.150–2.392 s with 10–11 solves at 0.125–0.161 ms per solve.

## Convex-band orientation gate

| Coupon / mode | Result | Gates E D C X O V T R M G | P95/max ° | Wrong / contact | Loaded cross / rev | Tiny | Fed air | Residue / ideal mm² | Cut mm | Plan s | Evidence |
| --- | --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | --- |
| b-convex-band / wavefront base | Pass | P P P P — P P P P P | 42.0/50.0 | 0.000 / 0 | 0 / 0 | 0/0 | 0.0% | 0.000/1277.736 | 1417.22 | 2.544 | [Base](b-convex-band-twin-gate-base.png) |
| b-convex-band / wavefront rotate | Match | P P P P — P P P P P | 42.0/49.5 | 0.000 / 0 | 1 / 0 | 0/0 | 0.0% | 0.000/1276.383 | 1417.22 | 2.465 | [Rotate](b-convex-band-twin-gate-rotate.png) |
| b-convex-band / wavefront mirror | Match | P P P P — P P P P P | 42.0/49.0 | 0.000 / 0 | 2 / 0 | 0/0 | 0.0% | 0.000/1277.736 | 1413.12 | 3.236 | [Mirror](b-convex-band-twin-gate-mirror.png) |
| b-convex-band / harmonic-trial base | Pass | P P P P — P P P P P | 40.0/46.5 | 0.000 / 0 | 0 / 0 | 0/14 | 6.1% | 1.195/1277.736 | 1256.02 | 0.332 | [Harmonic](b-convex-band-harmonic.png) |

| Wavefront replay | Solves | Total solve ms | Mean solve ms | Open starts C / tangent / arc / lift | Open ends C / tangent / arc / lift |
| --- | ---: | ---: | ---: | ---: | ---: |
| a-straight-band / base | 3 | 0.165 | 0.055 | 1 / 3 / 0 / 0 | 1 / 3 / 0 / 0 |
| a-straight-band / rotate | 3 | 0.147 | 0.049 | 1 / 3 / 0 / 0 | 1 / 3 / 0 / 0 |
| a-straight-band / mirror | 3 | 0.176 | 0.059 | 1 / 3 / 0 / 0 | 1 / 3 / 0 / 0 |
| b-convex-band / base | 11 | 1.734 | 0.158 | 0 / 2 / 0 / 0 | 0 / 2 / 0 / 0 |
| b-convex-band / rotate | 11 | 1.467 | 0.133 | 0 / 2 / 0 / 0 | 0 / 2 / 0 / 0 |
| b-convex-band / mirror | 10 | 1.652 | 0.165 | 0 / 2 / 0 / 0 | 0 / 2 / 0 / 0 |

The retained candidate also passes the straight-band gate. It cuts 228.25 mm in each variant with zero reachable residue and the same four pass tags. The respective plan times in base, rotate and mirror order are 2.203, 2.349 and 2.194 s. All three convex-band variants emit six offset rings, two one-way offsets and one wall offset. The gate uses the count of same-family crossings, zero in all three variants. The Cross column reports the independent loaded count. Repeat plan times were 2.845–2.985 s on a and 3.595–3.873 s on b, with mean solve times of 0.061–0.073 ms on a and 0.189–0.198 ms on b. [Diagnosis and reproduction](report.md)

| Wavefront coupon | Same-family crossings, base / rotate / mirror | Across-family crossings, base / rotate / mirror |
| --- | ---: | ---: |
| a-straight-band | 0 / 0 / 0 | 0 / 0 / 0 |
| b-convex-band | 0 / 0 / 0 | 4 / 4 / 5 |

## Straight-band orientation gate

| Coupon / mode | Result | Gates E D C X O V T R M G | P95/max ° | Wrong / contact | Cross / rev | Tiny | Fed air | Residue / ideal mm² | Cut mm | Plan s | Evidence |
| --- | --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | --- |
| a-straight-band / wavefront base | Pass | P P P P — P P P P P | 46.0/46.0 | 0.000 / 0 | 0 / 0 | 0/0 | 0.0% | 0.000/351.343 | 230.21 | 0.461 | [Base](a-straight-band-chart-base.png) |
| a-straight-band / wavefront rotate | Match | P P P P — P P P P P | 46.0/46.5 | 0.000 / 0 | 0 / 0 | 0/0 | 0.0% | 0.000/350.007 | 230.21 | 0.503 | [Rotate](a-straight-band-chart-rotate.png) |
| a-straight-band / wavefront mirror | Match | P P P P — P P P P P | 46.0/46.0 | 0.000 / 0 | 0 / 0 | 0/0 | 0.0% | 0.000/351.343 | 230.21 | 0.484 | [Mirror](a-straight-band-chart-mirror.png) |
| a-straight-band / harmonic-trial | FAIL | P P P F — P F F F P | 44.5/52.0 | 0.000 / 0 | 1 / 0 | 5/5 | 8.4% | 44.569/351.343 | 755.05 | 3.570 | [Machinist view](a-straight-band-harmonic.png) |

Each wavefront variant emits three one-way passes and one exact wall pass. Each takes three solves, averaging 0.057, 0.064 and 0.058 ms in base, rotate and mirror order. Starts and ends each use three tangents and one already-cleared end. The stay-down route is lifted when it cannot preserve the shared travel margin after allowing for lattice phase. Every pass still starts and ends in cleared space. The independent planar replay finds no contacting links.

## Fixed-wall Poisson replay

The replay uses the run 16 gate order E D C X O V T R M G. Gate X requires zero loaded crossings. The replay also reports the run 17 same-family measure. Posted gate O is unmeasured for these isolated coupons. Harmonic-trial rows use the unchanged planner and the same frozen input.

| Coupon / mode | Result | Gates | P95/max ° | Wrong / contact | Cross / rev | Tiny | Fed air | Residue / ideal mm² | Cut mm | Plan s | Evidence |
| --- | --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | --- |
| a-straight-band / wavefront | Pass | P P P P — P P P P P | 46.0/46.0 | 0.000 / 0 | 0 / 0 | 0/0 | 0.0% | 0.000/351.343 | 226.62 | 0.286 | [Machinist view](a-straight-band-fixed-wall.png) |
| a-straight-band / harmonic-trial | FAIL | P P P F — P F F F P | 44.5/52.0 | 0.000 / 0 | 1 / 0 | 5/5 | 8.4% | 44.569/351.343 | 755.05 | 3.570 | [Machinist view](a-straight-band-harmonic.png) |
| b-convex-band / wavefront | Pass | P P P P — P P P P P | 42.0/50.0 | 0.000 / 0 | 0 / 0 | 0/0 | 0.0% | 0.000/1277.736 | 1413.59 | 2.165 | [Machinist view](b-convex-band-fixed-wall.png) |
| b-convex-band / harmonic-trial | Pass | P P P P — P P P P P | 40.0/46.5 | 0.000 / 0 | 0 / 0 | 0/14 | 6.1% | 1.195/1277.736 | 1256.02 | 0.332 | [Machinist view](b-convex-band-harmonic.png) |
| c-round-pocket / wavefront | STOP | — — P P — P P F F P | — | 0.000 / 0 | 0 / 0 | 0/0 | 0.0% | 907.453/907.453 | 0.00 | 0.054 | [Source entry and stopped replay](c-round-pocket-fixed-wall.png) |
| c-round-pocket / harmonic-trial | FAIL | P P P F — F F F F P | 34.0/47.0 | 0.000 / 0 | 60 / 20 | 40/40 | 47.0% | 729.615/907.453 | 77.94 | 0.412 | [Machinist view](c-round-pocket-harmonic.png) |

| Wavefront replay | Solves | Total solve ms | Mean solve ms | Open starts C / tangent / arc / lift | Open ends C / tangent / arc / lift |
| --- | ---: | ---: | ---: | ---: | ---: |
| a-straight-band | 3 | 0.147 | 0.049 | 1 / 3 / 0 / 0 | 1 / 3 / 0 / 0 |
| b-convex-band | 11 | 1.569 | 0.143 | 0 / 2 / 0 / 0 | 0 / 2 / 0 / 0 |
| c-round-pocket | 0 | 0.000 | — | 0 / 0 / 0 / 0 | 0 / 0 / 0 / 0 |

On a, three one-way fronts retreat to tangent exits and the final exact wall pass reaches already-cleared centres at both ends. All 44 at-depth rapid chords passed the independent clearance replay. The source is `s = 0.05 / L²`, where `L` is the maximum of the component's coarse-grid radius about its centroid and the grid pitch. Scaling the coupon and tool together preserves the dimensionless stencil source `s · pitch²`. The solver uses `u = 0` at cleared faces and `u = 1` at wall faces.

On b, six full fronts blend through five spiral joins, then two open cuts follow the remaining crescents. A single full exact wall lap finishes the strip. The two wall tags identify the fed spans on either side of a cleared interval in that lap. The evaluator finds zero loaded, same-family and between-family crossings. The independent rapid replay passes. The wall lap records 0.098 mm above the normal engagement limit, or 0.0069% of the lateral cut. The measured maximum is 50.0°.

Reflecting the two open cuts about the coupon's centreline gives a 0.68 mm median, 1.26 mm P95 and 1.40 mm maximum nearest-centreline distance, measured at their fed chord endpoints. Both cuts have matching C shapes at the 1.5 mm field pitch. The respective fed lengths are 73.92 and 73.53 mm. The outside spiral has its continuous seam on the side determined by the incoming pose.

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
