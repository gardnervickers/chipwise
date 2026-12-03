# S5 B+A independent verification at 09d1fdeb

| Metric | Claimed | Reproduced | Result |
| --- | --- | --- | --- |
| Production inputs relative to 4605c8c2 | No diff | No diff | MATCH |
| Cached camcheck SHA-256 | c99bad6e1c81651cb0cb7380291df26b5cbfc17d5bc22b53d4a624125ff6acc3 | c99bad6e1c81651cb0cb7380291df26b5cbfc17d5bc22b53d4a624125ff6acc3 | MATCH |

## Whole schedules

Posted zero checks are engaged link mm, nonclimb mm, rapid collisions, entry violations, omitted cut chords and omitted entry chords. Independent zero checks are uncleared link chords, nonclimb mm, protected chords and illegal centres.

### Bracket

| Metric | Claimed | Reproduced | Result |
| --- | --- | --- | --- |
| Posted zero checks | 0.000 / 0.000 / 0 / 0 / 0 / 0 | 0.000 / 0.000 / 0 / 0 / 0 / 0 | MATCH |
| Independent zero checks | 0 / 0.000 / 0 / 0 | 0 / 0.000 / 0 / 0 | MATCH |
| Posted non-cutting B+A / kernel (s) | 141.264 / 622.617 | 141.264 / 622.617 | MATCH |
| Posted exit | 0 | 0 | MATCH |
| Reachable residue (mm²) | 26.314 | 26.314 | MATCH |
| Independent lifts | 129 | 129 | MATCH |
| Posted retract groups | 25 | 25 | MATCH |
| Levels compared / posted / compare exit | 7 / 7 / 0 | 7 / 7 / 0 | MATCH |

### Mold

| Metric | Claimed | Reproduced | Result |
| --- | --- | --- | --- |
| Posted zero checks | 0.000 / 0.000 / 0 / 0 / 0 / 0 | 0.000 / 0.000 / 0 / 0 / 0 / 0 | MATCH |
| Independent zero checks | 0 / 0.000 / 0 / 0 | 0 / 0.000 / 0 / 0 | MATCH |
| Posted non-cutting B+A / kernel (s) | 260.159 / 542.651 | 260.159 / 542.651 | MATCH |
| Posted exit | 0 | 0 | MATCH |
| Reachable residue (mm²) | 781.102 | 781.102 | MATCH |
| Independent lifts | 368 | 368 | MATCH |
| Posted retract groups | 58 | 58 | MATCH |
| Levels compared / posted / compare exit | 18 / 18 / 0 | 18 / 18 / 0 | MATCH |

### Manifold

| Metric | Claimed | Reproduced | Result |
| --- | --- | --- | --- |
| Posted zero checks | 0.000 / 0.000 / 0 / 0 / 0 / 0 | 0.000 / 0.000 / 0 / 0 / 0 / 0 | MATCH |
| Independent zero checks | 0 / 0.000 / 0 / 0 | 0 / 0.000 / 0 / 0 | MATCH |
| Posted non-cutting B+A / kernel (s) | 986.873 / 844.841 | 986.873 / 844.841 | MATCH |
| Posted exit | 101 on non-cutting | 101 on non-cutting | MATCH |
| Reachable residue (mm²) | 1,031.616 | 1,031.616 | MATCH |
| Independent lifts | 1709 | 1709 | MATCH |
| Posted retract groups | 36 | 36 | MATCH |
| Levels compared / posted / compare exit | 12 / 12 / 0 | 12 / 12 / 0 | MATCH |

## Plan timing

Planner / link certification / full process in seconds. Host timing is informational.

| Sample | Claimed | Reproduced |
| --- | --- | --- |
| Bracket | 35.710 / 12.135 / 51.312 | 35.797 / 11.797 / 51.020 |
| Mold | 45.348 / 3.792 / 71.388 | 44.269 / 3.708 / 70.110 |
| Manifold | 202.838 / 2.010 / 271.268 | 220.931 / 2.337 / 292.320 |

## Refusal and route inventory

Counts are posted pass, wall start, wall transfer, existing route, direct route, lattice route and route budget.

| Sample | Claimed | Reproduced | Result |
| --- | --- | --- | --- |
| Bracket | 15 / 12 / 0 / 0 / 0 / 0 / 0 | 15 / 12 / 0 / 0 / 0 / 0 / 0 | MATCH |
| Mold | 223 / 251 / 71 / 0 / 0 / 15 / 0 | 223 / 251 / 71 / 0 / 0 / 15 / 0 | MATCH |
| Manifold | 290 / 90 / 2 / 0 / 1 / 0 / 0 | 290 / 90 / 2 / 0 / 1 / 0 / 0 | MATCH |

The shipped inventory reports scope totals. The separate refusal trace supplied the subclass counts in the claims.

Subclass order is fed contact, axial mismatch, blocked endpoint, axial proof limit and other.

| Metric | Claimed | Reproduced | Result |
| --- | --- | --- | --- |
| Bracket posted_pass | 0 / 15 / 0 / 0 / 0 | Tracing output absent | UNVERIFIED |
| Bracket wall_run | 0 / 12 / 0 / 0 / 0 | Tracing output absent | UNVERIFIED |
| Bracket wall_transfer | 0 / 0 / 0 / 0 / 0 | Tracing output absent | UNVERIFIED |
| Mold posted_pass | 0 / 13 / 210 / 0 / 0 | Tracing output absent | UNVERIFIED |
| Mold wall_run | 0 / 251 / 0 / 0 / 0 | Tracing output absent | UNVERIFIED |
| Mold wall_transfer | 0 / 0 / 71 / 0 / 0 | Tracing output absent | UNVERIFIED |
| Manifold posted_pass | 0 / 153 / 137 / 0 / 0 | Tracing output absent | UNVERIFIED |
| Manifold wall_run | 0 / 90 / 0 / 0 / 0 | Tracing output absent | UNVERIFIED |
| Manifold wall_transfer | 0 / 0 / 2 / 0 / 0 | Tracing output absent | UNVERIFIED |

## Per-level reachable residue

### Bracket

| Level | Claimed B+A / kernel (mm²) | Reproduced B+A / kernel (mm²) | Result |
| --- | --- | --- | --- |
| L0 | 8.771 / 17.262 | 8.771 / 17.262 | MATCH |
| L1 | 8.771 / 14.959 | 8.771 / 14.959 | MATCH |
| L2 | 8.771 / 13.975 | 8.771 / 13.975 | MATCH |
| L3 | 0.000 / 0.000 | 0.000 / 0.000 | MATCH |
| L4 | 0.000 / 0.000 | 0.000 / 0.000 | MATCH |
| L5 | 0.000 / 0.000 | 0.000 / 0.000 | MATCH |
| L6 | 0.000 / 0.000 | 0.000 / 0.000 | MATCH |

### Mold

| Level | Claimed B+A / kernel (mm²) | Reproduced B+A / kernel (mm²) | Result |
| --- | --- | --- | --- |
| L0 | 10.195 / 0.000 | 10.195 / 0.000 | MATCH |
| L1 | 9.088 / 0.000 | 9.088 / 0.000 | MATCH |
| L2 | 0.000 / 0.000 | 0.000 / 0.000 | MATCH |
| L3 | 100.037 / 47.294 | 100.037 / 47.294 | MATCH |
| L4 | 66.823 / 0.000 | 66.823 / 0.000 | MATCH |
| L5 | 13.482 / 0.000 | 13.482 / 0.000 | MATCH |
| L6 | 0.000 / 0.000 | 0.000 / 0.000 | MATCH |
| L7 | 12.639 / 0.000 | 12.639 / 0.000 | MATCH |
| L8 | 0.000 / 0.000 | 0.000 / 0.000 | MATCH |
| L9 | 0.000 / 0.009 | 0.000 / 0.009 | MATCH |
| L10 | 2.707 / 0.009 | 2.707 / 0.009 | MATCH |
| L11 | 344.962 / 170.886 | 344.962 / 170.886 | MATCH |
| L12 | 209.153 / 122.625 | 209.153 / 122.625 | MATCH |
| L13 | 7.436 / 5.335 | 7.436 / 5.335 | MATCH |
| L14 | 3.788 / 3.322 | 3.788 / 3.322 | MATCH |
| L15 | 0.791 / 0.791 | 0.791 / 0.791 | MATCH |
| L16 | 0.000 / 0.000 | 0.000 / 0.000 | MATCH |
| L17 | 0.000 / 0.000 | 0.000 / 0.000 | MATCH |

### Manifold

| Level | Claimed B+A / kernel (mm²) | Reproduced B+A / kernel (mm²) | Result |
| --- | --- | --- | --- |
| L0 | 47.039 / 40.289 | 47.039 / 40.289 | MATCH |
| L1 | 0.000 / 2.549 | 0.000 / 2.549 | MATCH |
| L2 | 224.578 / 184.535 | 224.578 / 184.535 | MATCH |
| L3 | 231.750 / 190.696 | 231.750 / 190.696 | MATCH |
| L4 | 26.367 / 22.931 | 26.367 / 22.931 | MATCH |
| L5 | 169.541 / 154.793 | 169.541 / 154.793 | MATCH |
| L6 | 168.390 / 188.288 | 168.390 / 188.288 | MATCH |
| L7 | 163.775 / 170.367 | 163.775 / 170.367 | MATCH |
| L8 | 0.044 / 0.000 | 0.044 / 0.000 | MATCH |
| L9 | 0.044 / 0.000 | 0.044 / 0.000 | MATCH |
| L10 | 0.044 / 0.000 | 0.044 / 0.000 | MATCH |
| L11 | 0.044 / 0.000 | 0.044 / 0.000 | MATCH |

## Coupon path identity against 97de0bf2

| Coupon | Claimed | Reproduced | Result | 97de0bf2 source |
| --- | --- | --- | --- | --- |
| d-off-centre-rectangle | 8/8 byte-identical | 8/8 byte-identical | MATCH | baseline receipts |
| e-one-boss | 8/8 byte-identical | 8/8 byte-identical | MATCH | fresh baseline |
| o-boss-bridge | 8/8 byte-identical | 8/8 byte-identical | MATCH | fresh baseline |
| r-boss-wall-corner | 8/8 byte-identical | 8/8 byte-identical | MATCH | baseline receipts |
| f-two-bosses | 8/8 byte-identical | 8/8 byte-identical | MATCH | baseline receipts |
| k-one-pass-skin | 8/8 byte-identical | 8/8 byte-identical | MATCH | fresh baseline |
| l-asymmetric-skin | 8/8 byte-identical | 8/8 byte-identical | MATCH | fresh baseline |
| q-exterior-thin-skin | 8/8 byte-identical | 8/8 byte-identical | MATCH | fresh baseline |
| s-thin-floor-pocket | 8/8 byte-identical | 8/8 byte-identical | MATCH | fresh baseline |
| All variants | 72/72 byte-identical | 72/72 byte-identical | MATCH | 24 archived / 48 fresh |

## Coupon residue gates

The published d rule uses the area cap and normalized spread. The f and r rules use fresh production kernel residue for each variant. The table also shows d against the fresh production kernel for the literal kernel comparison.

| Metric | Claimed | Reproduced | Result |
| --- | --- | --- | --- |
| d-off-centre-rectangle published gate | 8/8 | 8/8 | MATCH |
| d-off-centre-rectangle against kernel limit | 8/8 | 8/8 | MATCH |
| f-two-bosses published gate | 8/8 | 8/8 | MATCH |
| r-boss-wall-corner published gate | 8/8 | 8/8 | MATCH |

| Coupon | Variant | Residue (mm²) | Published limit (mm²) | Kernel limit (mm²) | Published gate | Kernel comparison |
| --- | --- | --- | --- | --- | --- | --- |
| d | base | 1.230 | 6.553 | 10.415 | PASS | PASS |
| d | rotate | 1.230 | 6.553 | 13.263 | PASS | PASS |
| d | shift | 1.230 | 6.553 | 10.477 | PASS | PASS |
| d | mirror | 1.230 | 6.553 | 10.415 | PASS | PASS |
| d | double | 4.922 | 26.214 | 65.180 | PASS | PASS |
| d | wall-plus | 1.266 | 6.553 | 10.116 | PASS | PASS |
| d | wall-minus | 1.863 | 6.553 | 13.632 | PASS | PASS |
| d | dump | 1.556 | 6.553 | 9.026 | PASS | PASS |
| f | base | 25.866 | 43.945 | 43.945 | PASS | PASS |
| f | rotate | 25.866 | 46.397 | 46.397 | PASS | PASS |
| f | shift | 25.866 | 46.301 | 46.301 | PASS | PASS |
| f | mirror | 27.396 | 52.330 | 52.330 | PASS | PASS |
| f | double | 103.465 | 215.262 | 215.262 | PASS | PASS |
| f | wall-plus | 26.596 | 43.444 | 43.444 | PASS | PASS |
| f | wall-minus | 33.170 | 42.891 | 42.891 | PASS | PASS |
| f | dump | 29.461 | 39.243 | 39.243 | PASS | PASS |
| r | base | 53.991 | 54.870 | 54.870 | PASS | PASS |
| r | rotate | 53.991 | 62.587 | 62.587 | PASS | PASS |
| r | shift | 53.991 | 71.191 | 71.191 | PASS | PASS |
| r | mirror | 57.621 | 87.003 | 87.003 | PASS | PASS |
| r | double | 215.965 | 220.148 | 220.148 | PASS | PASS |
| r | wall-plus | 47.065 | 75.568 | 75.568 | PASS | PASS |
| r | wall-minus | 48.059 | 48.401 | 48.401 | PASS | PASS |
| r | dump | 48.709 | 51.812 | 51.812 | PASS | PASS |

## Mold determinism

| Metric | Claimed | Reproduced | Result |
| --- | --- | --- | --- |
| Serialized after-path arrays | 18/18 byte-identical | 18/18 byte-identical | MATCH |

Second Mold plan process took 72.060 s.

**Overall MATCH for reproduced claims.**

9 rows remain unverified.
