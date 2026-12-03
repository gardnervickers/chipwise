# S5 run 23 · closed wavefront regions

Baseline is release `509c883c`. Plans use one Rayon worker. Timings are single wall-clock measurements on the shared host. Coupon residue uses the independent R/64 raster. The limit is the larger of 1 mm² at nominal scale and 0.5% of reachable stock. The double-size rows report physical areas and a scaled gate. Zero gates are travel contact chords, wrong-direction mm, rapid collision chords and omitted posted chords. The planar coupon harness cannot measure posted omissions. X counts proper crossings between different passes within one family.

For seeded non-circular pockets, the new path takes one live-stock distance level set at a time, clipped to the legal wall. The scalar is normalized by the configured stepover. Each committed sweep updates the distance solve and the active components. The bounded arrival search tries tangent and rolled approaches and keeps a certified loaded prefix when a full span fails. Exact wall strips and rounded corner passes use the existing engagement certificate and finishing allowance.

## d-off-centre-rectangle

All eight variants pass residue, X, and the measured planar safety checks. Terminal corner passes follow tangent fillets between adjacent wall faces and use the recorded finishing allowance where needed.

Base finish allowance used 0.769% of lateral cutting. [Baseline machinist view](d/before.png) · [Run 23 machinist view](d/after.png)

| Variant | Reachable mm² before → after / gate | Zero gates before → after | X before → after | Plan s before → after |
| --- | ---: | --- | ---: | ---: |
| base | 1098.949 → 2.188 / 6.553 | 0 / 0.000 / 0 / — → 0 / 0.000 / 0 / — | 0 → 0 | 0.090 → 0.944 |
| rotate | 1098.949 → 2.188 / 6.553 | 0 / 0.000 / 0 / — → 0 / 0.000 / 0 / — | 0 → 0 | 0.072 → 0.930 |
| shift | 1098.949 → 2.188 / 6.553 | 0 / 0.000 / 0 / — → 0 / 0.000 / 0 / — | 0 → 0 | 0.072 → 0.938 |
| mirror | 1094.361 → 2.180 / 6.553 | 0 / 0.000 / 0 / — → 0 / 0.000 / 0 / — | 0 → 0 | 0.079 → 0.938 |
| double | 4395.797 → 8.754 / 26.214 | 0 / 0.000 / 0 / — → 0 / 0.000 / 0 / — | 0 → 0 | 0.073 → 0.946 |
| wall-plus | 1098.949 → 2.188 / 6.553 | 0 / 0.000 / 0 / — → 0 / 0.000 / 0 / — | 0 → 0 | 0.072 → 0.940 |
| wall-minus | 1098.949 → 2.742 / 6.553 | 0 / 0.000 / 0 / — → 0 / 0.000 / 0 / — | 0 → 0 | 0.076 → 1.179 |
| dump | 1098.949 → 2.197 / 6.553 | 0 / 0.000 / 0 / — → 0 / 0.000 / 0 / — | 0 → 0 | 0.073 → 0.956 |

## e-one-boss

Residue fails all eight variants. The input has two separate legal centre regions and supplies one entry. The populated lobe advances. The other lobe needs its own certified entry.

- 782.481 mm² at (52.453, 23.953). Planner recorded `no certified pocket front from the live bank`.
- 4.201 mm² at (10.172, 8.297). Planner recorded `wall vertex had no certified climb approach from cleared stock`.

Base finish allowance used 0.205% of lateral cutting. [Baseline machinist view](e/before.png) · [Run 23 machinist view](e/after.png)

| Variant | Reachable mm² before → after / gate | Zero gates before → after | X before → after | Plan s before → after |
| --- | ---: | --- | ---: | ---: |
| base | 1555.664 → 787.755 / 9.367 | 0 / 0.000 / 0 / — → 0 / 0.000 / 0 / — | 0 → 0 | 0.262 → 2.363 |
| rotate | 1555.664 → 787.755 / 9.367 | 0 / 0.000 / 0 / — → 0 / 0.000 / 0 / — | 0 → 0 | 0.263 → 2.377 |
| shift | 1555.664 → 787.755 / 9.367 | 0 / 0.000 / 0 / — → 0 / 0.000 / 0 / — | 0 → 0 | 0.263 → 2.383 |
| mirror | 1114.998 → 784.107 / 9.367 | 0 / 0.000 / 0 / — → 0 / 0.000 / 0 / — | 0 → 0 | 0.414 → 2.783 |
| double | 6222.656 → 3151.020 / 37.468 | 0 / 0.000 / 0 / — → 0 / 0.000 / 0 / — | 0 → 0 | 0.261 → 2.355 |
| wall-plus | 1555.559 → 787.913 / 9.367 | 0 / 0.000 / 0 / — → 0 / 0.000 / 0 / — | 0 → 0 | 0.262 → 2.361 |
| wall-minus | 1555.734 → 821.566 / 9.367 | 0 / 0.000 / 0 / — → 0 / 0.000 / 0 / — | 0 → 0 | 0.276 → 3.035 |
| dump | 1555.673 → 795.639 / 9.367 | 0 / 0.000 / 0 / — → 0 / 0.000 / 0 / — | 0 → 0 | 0.201 → 1.738 |

## o-boss-bridge

Residue fails all eight variants. Stock remains at the two boss–wall bridges. The bounded finish search could not certify a climb approach into the remaining cusp stock.

- 96.249 mm² at (35.859, 9.328). Planner recorded `wall vertex had no certified climb approach from cleared stock`.
- 91.345 mm² at (35.953, 38.578). Planner recorded `wall vertex had no certified climb approach from cleared stock`.

Base finish allowance used 0.486% of lateral cutting. [Baseline machinist view](o/before.png) · [Run 23 machinist view](o/after.png)

| Variant | Reachable mm² before → after / gate | Zero gates before → after | X before → after | Plan s before → after |
| --- | ---: | --- | ---: | ---: |
| base | 1521.369 → 189.686 / 9.564 | 0 / 0.000 / 0 / — → 0 / 0.000 / 0 / — | 0 → 0 | 0.244 → 3.773 |
| rotate | 1521.369 → 189.686 / 9.564 | 0 / 0.000 / 0 / — → 0 / 0.000 / 0 / — | 0 → 0 | 0.247 → 3.770 |
| shift | 1521.369 → 189.686 / 9.564 | 0 / 0.000 / 0 / — → 0 / 0.000 / 0 / — | 0 → 0 | 0.252 → 3.803 |
| mirror | 1521.369 → 188.429 / 9.564 | 0 / 0.000 / 0 / — → 0 / 0.000 / 0 / — | 0 → 0 | 0.255 → 5.358 |
| double | 6085.477 → 758.742 / 38.255 | 0 / 0.000 / 0 / — → 0 / 0.000 / 0 / — | 0 → 0 | 0.255 → 3.787 |
| wall-plus | 1521.264 → 190.793 / 9.563 | 0 / 0.000 / 0 / — → 0 / 0.000 / 0 / — | 0 → 0 | 0.258 → 3.911 |
| wall-minus | 1521.686 → 220.052 / 9.565 | 0 / 0.000 / 0 / — → 0 / 0.000 / 0 / — | 0 → 0 | 0.256 → 4.528 |
| dump | 1521.352 → 231.688 / 9.564 | 0 / 0.000 / 0 / — → 0 / 0.000 / 0 / — | 0 → 0 | 0.250 → 3.233 |

## r-boss-wall-corner

Residue fails all eight variants. The largest remaining patch is at the wall–boss pinch. The terminal exact-wall and fillet candidates fail to reach the last stock from a cleared arrival.

- 58.377 mm² at (33.891, 17.203). Planner recorded `wall vertex had no certified climb approach from cleared stock`.
- 8.402 mm² at (27.141, 40.547). Planner recorded `wall vertex had no certified climb approach from cleared stock`.

Base finish allowance used 0.325% of lateral cutting. [Baseline machinist view](r/before.png) · [Run 23 machinist view](r/after.png)

| Variant | Reachable mm² before → after / gate | Zero gates before → after | X before → after | Plan s before → after |
| --- | ---: | --- | ---: | ---: |
| base | 484.928 → 68.810 / 3.578 | 0 / 0.000 / 0 / — → 0 / 0.000 / 0 / — | 0 → 0 | 0.039 → 0.919 |
| rotate | 484.928 → 68.810 / 3.578 | 0 / 0.000 / 0 / — → 0 / 0.000 / 0 / — | 0 → 0 | 0.039 → 0.913 |
| shift | 484.928 → 68.810 / 3.578 | 0 / 0.000 / 0 / — → 0 / 0.000 / 0 / — | 0 → 0 | 0.039 → 0.915 |
| mirror | 486.888 → 63.185 / 3.578 | 0 / 0.000 / 0 / — → 0 / 0.000 / 0 / — | 0 → 0 | 0.042 → 0.758 |
| double | 1939.711 → 275.238 / 14.312 | 0 / 0.000 / 0 / — → 0 / 0.000 / 0 / — | 0 → 0 | 0.039 → 0.919 |
| wall-plus | 484.778 → 63.554 / 3.577 | 0 / 0.000 / 0 / — → 0 / 0.000 / 0 / — | 0 → 0 | 0.039 → 0.983 |
| wall-minus | 485.112 → 73.512 / 3.579 | 0 / 0.000 / 0 / — → 0 / 0.000 / 0 / — | 0 → 0 | 0.039 → 0.883 |
| dump | 484.910 → 87.662 / 3.578 | 0 / 0.000 / 0 / — → 0 / 0.000 / 0 / — | 0 → 0 | 0.039 → 0.590 |

## f-two-bosses

Residue fails all eight variants. The remaining stock lies at the boss–wall junctions and at the centre tips facing between the bosses. The base X witness crosses corner-peel chords 5305 and 5331 at (47.423, 35.316) mm in the evaluator chart.

- 7.734 mm² at (42.703, 8.016). Planner recorded `wall vertex had no certified climb approach from cleared stock`.
- 5.739 mm² at (42.328, 39.891). Planner recorded `wall vertex had no certified climb approach from cleared stock`.
- 5.687 mm² at (29.484, 40.172). Planner recorded `wall vertex had no certified climb approach from cleared stock`.
- 5.651 mm² at (29.578, 7.922). Planner recorded `wall vertex had no certified climb approach from cleared stock`.

Base finish allowance used 0.308% of lateral cutting. [Baseline machinist view](f/before.png) · [Run 23 machinist view](f/after.png)

| Variant | Reachable mm² before → after / gate | Zero gates before → after | X before → after | Plan s before → after |
| --- | ---: | --- | ---: | ---: |
| base | 836.728 → 45.132 / 9.524 | 0 / 0.000 / 0 / — → 0 / 0.000 / 0 / — | 109 → 1 | 0.603 → 2.791 |
| rotate | 836.728 → 45.132 / 9.524 | 0 / 0.000 / 0 / — → 0 / 0.000 / 0 / — | 109 → 1 | 0.599 → 2.844 |
| shift | 836.728 → 45.132 / 9.524 | 0 / 0.000 / 0 / — → 0 / 0.000 / 0 / — | 109 → 1 | 0.601 → 2.954 |
| mirror | 836.728 → 45.132 / 9.524 | 0 / 0.000 / 0 / — → 0 / 0.000 / 0 / — | 109 → 1 | 0.600 → 2.910 |
| double | 3346.910 → 180.527 / 38.095 | 0 / 0.000 / 0 / — → 0 / 0.000 / 0 / — | 109 → 1 | 0.603 → 3.038 |
| wall-plus | 836.481 → 44.886 / 9.523 | 0 / 0.000 / 0 / — → 0 / 0.000 / 0 / — | 109 → 1 | 0.604 → 2.876 |
| wall-minus | 823.562 → 38.540 / 9.525 | 0 / 0.000 / 0 / — → 0 / 0.000 / 0 / — | 15 → 0 | 0.519 → 3.063 |
| dump | 877.034 → 78.486 / 9.524 | 0 / 0.000 / 0 / — → 0 / 0.000 / 0 / — | 1 → 0 | 0.498 → 1.402 |

## Manifold

The isolated runs use the Oracle level dumps, a 45-second driver and the run 15d posted model. The independent section replay measures the resulting paths after the schedule's transfer certification. On L5, a diagnostic plan without the posted model had zero independent link contacts. The scheduled isolated result first reports contact near (63.624, 45.035) mm. The largest remaining closed-region patches reach the protected centre limit around the two bridges.

| Level | Kernel reachable mm² | Wavefront baseline → run 23 mm² | Plan s before → after | Independent travel contacts before → after | X before → after |
| --- | ---: | ---: | ---: | ---: | ---: |
| L5 | 154.793 | 1491.047 → 332.921 | 0.262 → 6.203 | 0 → 152 | 1 → 2 |
| L6 | 188.288 | 1491.029 → 333.606 | 0.258 → 6.210 | 0 → 167 | 1 → 2 |

L5 leaves 102.691 and 98.780 mm² at (41.672, 22.453) and (42.422, 51.516) mm. L6 leaves 103.456 and 98.754 mm² at (41.578, 22.547) and (42.422, 51.516) mm. Both isolated levels measure zero rapid collision chords and zero non-climb length.

The wavefront baseline passed production camcheck with all four gate counts at zero. Run 23 processed all 12 levels and wrote a receipt before exiting 101. Posted fed-link contacts, wrong-direction moves and rapid collisions were all zero. Arrival certification omitted 759 planned cut chords at L2 and 759 at L3. The first witnesses are chords 1370 and 1778 respectively, from approximately (20.834, 34.685) to (20.341, 34.182) mm. The receipt reports `no_certified_arrival` for every omitted cut chord. It reports zero entry omissions, zero additional losses in the post and floor cutting on every level.

| Whole schedule metric | Kernel | Wavefront baseline | Run 23 |
| --- | ---: | ---: | ---: |
| Reachable residue, mm² | 954.448 | 8292.146 | 3098.039 |
| Posted cycle, s | 2601.596 | 1139.923 | 1593.552 |
| Posted cutting, s | 1339.354 | 773.651 | 1097.823 |
| Posted fed links plus rapids, s | 844.841 | 145.691 | 352.302 |
| Posted entry, s | 417.401 | 220.581 | 143.426 |

The run used the cached run 20b release executable `/private/tmp/chipwise-run20b-perf/cam-target/release/deps/chipwise_cam-fb661380b5ec815f`. Production source, manifests, posts, replay models and STEP inputs match `4605c8c2`. The receipt and isolated comparisons are under `/private/tmp/s5-run23/manifold-*-frozen/`.

## Scope and regression checks

Bracket L0–L6 match the `509c883c` serialized after-paths, pass, lead and link tags, path exceptions, finishing stretches and incoming transfers byte for byte.

All 88 variants of a, b, c, g, h, i, k, l, n, p and q preserve or improve measured reachable residue, travel safety, climb and same-family crossings. The 72 variants outside h and i also match the baseline serialized path and tags. H and i clear more stock and take longer to plan. Base h changes from 0.142 to 2.504 s and base i changes from 0.090 to 1.236 s.

The focused release wavefront unit test passed. The second test was ignored because it expects dumps under the repository target directory. The Bracket and Manifold dump replays above used the Oracle inputs directly.

The added planner diff had zero matches for fixture literals `114`, `84`, `104`, `74`, `8.4`, `16.8`, hard-coded level indices or literal XY pairs. The changes use cutter-relative lengths, live stock and legal-centre geometry. Production source files match the cached replay build.
