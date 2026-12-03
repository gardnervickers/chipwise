# S5 run 21 · Mold L11 and Manifold L5/L6

Release at `f74945ad`, one Rayon worker, frozen Oracle inputs and the run 15d posted models. Each isolated trace uses the same 45-second subprocess driver as 19b. Reachable residue is measured on the frozen section with the independent R/64 raster. The first terminal component rejection is labelled “first stop.” Raw trial errors can precede it when a later trial succeeds.

| Isolated level | Run 21 outcome | Kernel mm² | Run 21 mm² | 19b wavefront mm² | Plan s, min of 3 | First stop in dump chart XY mm |
| --- | --- | ---: | ---: | ---: | ---: | --- |
| Mold L11 | 45 s watchdog. Returned under 180 s | 170.886 | 475.312 | 947.417 | — | active component has no cleared centre at its boundary at (87.784, 19.678) |
| Manifold L5 | Returned | 154.793 | 1512.009 | —, timed out | 1.066 | closed front has no certified full lap with cleared leads at (59.041, 45.151) |
| Manifold L6 | Returned | 188.288 | 1511.991 | —, timed out | 0.922 | closed front has no certified full lap with cleared leads at (59.040, 45.152) |

- **Mold L11.** 232 Poisson solves, 2,404 reused source entry chords and 240 same-family crossing pairs. Largest reachable planner patch 340.822 mm² at (50.578, 41.109) in region 0.
- **Manifold L5.** 17 Poisson solves, 1,530 reused source entry chords and 3 same-family crossing pairs. Largest reachable planner patch 1383.609 mm² at (35.391, 31.922) (no region tag).
- **Manifold L6.** 17 Poisson solves, 1,850 reused source entry chords and 3 same-family crossing pairs. Largest reachable planner patch 1383.609 mm² at (35.391, 31.922) (no region tag).

The oblong-slot planner patch is 55.898 mm², versus 55.934 mm² in 19b. All 2,404 source entry chords were reused. The independent replay found 28 uncleared links, first at (119.818, 22.145) mm. 19b found one.

[Mold L11 comparison](mold-l11-wavefront-19b-21.png). Both panels use the isolated section. Orange shows independently measured residue.

[Manifold L5 comparison](manifold-l5-wavefront-19b-21.png). The left panel shows the repeated 19b exterior trial contours. The right shows run 21’s returned path and independent residue.

## Whole schedules

### Mold

The initial 140-second run emitted L0–L10. The longer run used a 320-second bound.

The whole schedule returned all 18 artifacts. Reachable residue was 1165.131 mm² versus kernel 350.271 mm². In 19b, Mold wavefront left 2534.757 mm².

Posted wavefront cycle 2256.507 s, cutting 1906.905 s, non-cutting 255.491 s and 16 entries (94.112 s). Kernel cycle 1720.449 s, cutting 922.710 s, non-cutting 542.651 s and 16 entries (255.089 s). Wavefront zero gates were 0 / 0 / 0 / 3 in fed-link contact / wrong direction / rapid-stock collision / omitted-chord order. Posted floor cutting was present at L0, L1, L2, L3, L4, L5, L6, L8, L9, L11, L12, L13, L17. Kernel floors missing from wavefront were L7, L10, L14.

The posted receipt was written before the test assertion. Its reported level failures were:

- L7 missing horizontal floor cutting
- L10 missing horizontal floor cutting
- L11 omitted 1 planned cut chords
- L12 omitted 2 planned cut chords
- L14 missing horizontal floor cutting

Scheduled L11 cut for 441.756 s across a 546.541-second posted cycle, including 2 entries. Its independent section residue was 475.304 mm².

### Manifold

The whole schedule returned all 12 artifacts. Reachable residue was 8469.158 mm² versus kernel 954.448 mm². In 19b, Manifold stopped while planning L5.

Posted wavefront cycle 1270.545 s, cutting 890.927 s, non-cutting 159.037 s and 16 entries (220.581 s). Kernel cycle 2601.596 s, cutting 1339.354 s, non-cutting 844.841 s and 17 entries (417.401 s). Wavefront zero gates were 0 / 0 / 0 / 0 in fed-link contact / wrong direction / rapid-stock collision / omitted-chord order. Posted floor cutting was present at L0, L1, L2, L3, L4, L5, L6, L7, L8, L9, L10, L11. Kernel floors missing from wavefront were none.

Production replay exit status was 0.

| Scheduled level | Posted cycle s | Cutting s | Non-cutting s | Entries / entry s | Reachable mm² |
| --- | ---: | ---: | ---: | ---: | ---: |
| L5 | 56.916 | 19.914 | 8.337 | 2 / 28.665 | 1511.956 |
| L6 | 70.635 | 19.914 | 8.424 | 2 / 42.298 | 1511.938 |

Raw plan traces, receipts and timing repetitions are in `target/run21/{mold,manifold}/`.
