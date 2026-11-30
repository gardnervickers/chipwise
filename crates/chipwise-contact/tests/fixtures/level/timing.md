# WP-11 level stack timing

Run from the project development shell.

```sh
cargo test -p chipwise-contact --release --test level_mold level_stack_timing -- --ignored --nocapture --test-threads=1
```

The mold stacks use a 6 mm ball. The shaft benchmark also runs a 6 mm flat,
a 6 mm bull with a 0.5 mm corner, a 2 mm tapered ball with a 0.15 radian
half-angle, and a 5 mm drill with a 2 radian point angle. All use 12 mm
cutting length, 0.3 mm allowance, and the 0.010 mm finishing budget
(0.003 mm for contact). The requested initial
fibre spacing is 1.0 mm and the minimum feature is 2.0 mm. Mold stack
bounds come from the projected fixture vertices with a chart margin.
Heights are one millimetre apart and cover the full projected height. The
shaft has eight rings with 48 vertices per ring, three-lobed radii, and
closed ends. Its chart axis is +X, its seam points along +Y, and its four
radii are 6.8, 8.2, 9.5, and 10.8 mm.

The timed region starts after mesh loading, BVH construction, and tool
preparation. The tilted mold uses a 30° rotation about X. The test prints
ambient load, elapsed time, throughput, resolved loop counts, unresolved
spots, and typed errors. Complete stack acceptance requires zero
unresolved spots and errors.

The recorded host is a MacBook Pro with an Apple M4 Max (10 performance
and 4 efficiency cores) and macOS 27.0.1. Rayon uses 14 workers.

| Workload | Levels | Wall time | Levels/s | Fibres | Fibres/s | Loops | Unresolved | Errors |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Mold, Z-up | 36 | 1.984 s | 18.15 | 107,652 | 54,266 | 62 | 0 | 0 |
| Mold, 30° | 72 | 4.041 s | 17.82 | 205,345 | 50,810 | 85 | 0 | 0 |
| Shaft, ball | 4 | 4.387 s | 0.91 | 194,047 | 44,229 | 9 | 0 | 0 |
| Shaft, flat | 4 | 3.598 s | 1.11 | 112,343 | 31,226 | 9 | 0 | 0 |
| Shaft, bull | 4 | 5.986 s | 0.67 | 130,539 | 21,808 | 9 | 0 | 0 |
| Shaft, tapered ball | 4 | 2.085 s | 1.92 | 140,161 | 67,220 | 9 | 0 | 0 |
| Shaft, drill | 4 | 2.459 s | 1.63 | 189,258 | 76,970 | 9 | 0 | 0 |

The Z-up run started at load averages of 74.53, 61.57, and 44.67.
The tilted run started at 70.88, 61.03, and 44.58. An earlier run during
the independent mold oracle took 6.315 s for Z-up and 11.826 s for the
tilted stack. The loop and fibre counts agreed.

The shaft rerun started at one-minute load averages between 123.83 and
146.36 while other checks were running. A prior ball-only run at load
74.53 took 1.332 s for the same fibre and loop counts. The independent
four-fibre review batch at radius 9.5 mm took 26.2 ms for flat, 7.2 ms for
bull, 1.9 ms for tapered ball, and 10.7 ms for drill on an intermediate
build. The final geometric certificate resolved the formerly stalled
full-period drill fibre at `x=-3.6823786546749897` in 7.46 ms.

The ball path accounts for the offset nose's axial roundoff and certifies
its spherical nose and cylindrical shank separately. The other shapes use
cached triangle projections and certify rotary spans with swept face
separation, anisotropic frustum bounds, or a guarded part witness. The
independent shaft test compares the resulting intervals with signed gouge
at the review's axial coordinates and at the 9.5 mm drill regression.

## Mold geometry oracle

```sh
cargo test -p chipwise-contact --release --test level_mold mold_levels_match_gouge_and_nesting -- --ignored --nocapture --test-threads=1
```

The oracle run resolved all 24 levels with 42 simple, nested loops. All
2,328 stratified chart points agreed with the independent classifier.
It checked 61,394 vertices and the same number of segment midpoints.
The maximum certified chart chord deviation was 0.002999 mm. WP-12's
lower bound certified all segment midpoints within 0.003 mm penetration.
For 18 vertices, WP-12 returned a wide distance bracket on dense facets.
The independent tool-solid distance thresholds certified those vertices
within 0.003 mm. The largest absolute bound directly certified by WP-12
at the other vertices was 0.0009974933 mm.
