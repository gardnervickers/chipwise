# S5 run 23 · closed wavefront regions

Baseline is release `509c883c`. Plans run with one Rayon worker. Coupon residue uses the independent R/64 raster. The limit is the larger of 1 mm² at nominal scale and 0.5% of reachable stock. Double-size areas are reported in physical units with a scaled gate. Zero gates are fed-link contact chords, wrong-direction mm, rapid collision chords and omitted chords. The planar coupon harness lacks the production STEP operation needed to measure omitted posted chords. X counts proper crossings between different passes within one family.

## d-off-centre-rectangle

All eight variants pass residue, X, and the measured planar safety checks. The base reduces reachable residue from 1,098.949 to 2.180 mm². The terminal corner passes follow tangent fillets between adjacent wall faces and check the recorded finishing allowance. [Baseline machinist view](d/before.png) · [Run 23 machinist view](d/after.png)

| Variant | Reachable mm² before → after / gate | Zero gates before → after | X before → after | Plan s before → after |
| --- | ---: | --- | ---: | ---: |
| base | 1098.949 → 2.180 / 6.553 | 0 / 0.000 / 0 / — → 0 / 0.000 / 0 / — | 0 → 0 | 0.090 → 1.073 |
| rotate | 1098.949 → 2.180 / 6.553 | 0 / 0.000 / 0 / — → 0 / 0.000 / 0 / — | 0 → 0 | 0.072 → 1.252 |
| shift | 1098.949 → 2.180 / 6.553 | 0 / 0.000 / 0 / — → 0 / 0.000 / 0 / — | 0 → 0 | 0.072 → 1.204 |
| mirror | 1094.361 → 2.180 / 6.553 | 0 / 0.000 / 0 / — → 0 / 0.000 / 0 / — | 0 → 0 | 0.079 → 1.032 |
| double | 4395.797 → 8.719 / 26.214 | 0 / 0.000 / 0 / — → 0 / 0.000 / 0 / — | 0 → 0 | 0.073 → 1.145 |
| wall-plus | 1098.949 → 2.180 / 6.553 | 0 / 0.000 / 0 / — → 0 / 0.000 / 0 / — | 0 → 0 | 0.072 → 1.035 |
| wall-minus | 1098.949 → 2.742 / 6.553 | 0 / 0.000 / 0 / — → 0 / 0.000 / 0 / — | 0 → 0 | 0.076 → 1.487 |
| dump | 1098.949 → 2.188 / 6.553 | 0 / 0.000 / 0 / — → 0 / 0.000 / 0 / — | 0 → 0 | 0.073 → 1.262 |

## e-one-boss

All variants miss reachable residue. The input has two separated legal centre regions and supplies one entry. The populated lobe advances. The other lobe has no cleared centre at its boundary and cannot be entered by an at-depth link. A separate certified entry would be needed to clear that lobe. [Baseline machinist view](e/before.png) · [Run 23 machinist view](e/after.png)

| Variant | Reachable mm² before → after / gate | Zero gates before → after | X before → after | Plan s before → after |
| --- | ---: | --- | ---: | ---: |
| base | 1555.664 → 781.110 / 9.367 | 0 / 0.000 / 0 / — → 0 / 0.000 / 0 / — | 0 → 0 | 0.262 → 5.143 |
| rotate | 1555.664 → 781.110 / 9.367 | 0 / 0.000 / 0 / — → 0 / 0.000 / 0 / — | 0 → 0 | 0.263 → 5.475 |
| shift | 1555.664 → 781.110 / 9.367 | 0 / 0.000 / 0 / — → 0 / 0.000 / 0 / — | 0 → 0 | 0.263 → 5.290 |
| mirror | 1114.998 → 781.339 / 9.367 | 0 / 0.000 / 0 / — → 0 / 0.000 / 0 / — | 0 → 0 | 0.414 → 3.844 |
| double | 6222.656 → 3124.441 / 37.468 | 0 / 0.000 / 0 / — → 0 / 0.000 / 0 / — | 0 → 0 | 0.261 → 5.279 |
| wall-plus | 1555.559 → 786.190 / 9.367 | 0 / 0.000 / 0 / — → 0 / 0.000 / 0 / — | 0 → 0 | 0.262 → 4.091 |
| wall-minus | 1555.734 → 807.653 / 9.367 | 0 / 0.000 / 0 / — → 0 / 0.000 / 0 / — | 0 → 0 | 0.276 → 3.363 |
| dump | 1555.673 → 793.802 / 9.367 | 0 / 0.000 / 0 / — → 0 / 0.000 / 0 / — | 0 → 0 | 0.201 → 2.464 |
