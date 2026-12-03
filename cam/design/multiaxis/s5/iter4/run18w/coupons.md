# S5 run 18w coupon audit

Gate order and columns follow [run 16](../run16/coupons.md). Gate X uses the [run 17](../run17/coupons.md) same-family crossing measure. The unchanged independent verifier measures engagement, direction, travel and geometry. The reach raster measures reachable residue. Gate O requires posted replay.

| Coupon / mode | Result | Gates E D C X O V T R M G | P95/max ° | Wrong / contact | Cross / rev | Tiny | Fed air | Residue / ideal mm² | Cut mm | Plan s | Evidence |
| --- | --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | --- |
| a-straight-band / wavefront | Pass | P P P P — P P P P P | 46.5/47.0 | 0.000 / 0 | 0 / 0 | 0/0 | 0.0% | 0.000/351.343 | 271.83 | 0.274 | [Machinist view](a-straight-band-amended.png) |
| a-straight-band / harmonic-trial | FAIL | P P P F — P F F F P | 44.5/52.0 | 0.000 / 0 | 1 / 0 | 5/5 | 8.4% | 44.569/351.343 | 755.05 | 1.852 | [Machinist view](a-straight-band-harmonic.png) |

Four warm-started Poisson solves at 1.5 mm pitch took 0.144 ms in total (0.036 ms per solve). This measures conjugate-gradient work with the current boundary, excluding the raster and certification. Four same-direction fronts enter and leave in cleared space. The tool cuts the exact legal-domain wall once, last, along the remaining strip. The 0.05 mm travel check covered 31 at-depth rapid chords with zero failures. The comparator also reports legacy pattern-count and spacing-uniformity misses outside these coupon gates. The harmonic row is the prior unchanged run on the same input.
