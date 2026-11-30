# Mold locate timing

Measured 2026-11-30 on a Mac16,6 with an Apple M4 Max, 10 performance
cores, 4 efficiency cores and 36 GB of RAM. Each timed row uses 14 Rayon
threads, the frozen mold tessellation, a 6 mm ball cutter with 12 mm
profile length and zero allowance, and a Rust release build in the
project Nix shell. Timed regions exclude mesh loading, BVH construction
and preparation of inputs passed to the timed API. Load averages are
the 1, 5 and 15 minute values immediately before a measured region.

## WP-10a baseline

| Solver | Workload | Time | Throughput | Start load average |
| --- | --- | ---: | ---: | --- |
| WP-10a axial | +Z, 200,000 points | 1.306 s | 153,102 points/s | 14.78 / 7.41 / 8.37 |
| WP-10a axial | 30° about X, 200,000 points | 1.519 s | 131,687 points/s | 13.47 / 7.47 / 8.38 |
| WP-10a axial, repeat | +Z, 200,000 points | 1.158 s | 172,765 points/s | 11.04 / 7.31 / 8.30 |
| WP-10a axial, repeat | 30° about X, 200,000 points | 1.409 s | 141,930 points/s | 11.04 / 7.31 / 8.30 |

## WP-10b before review

| Solver | Workload | Time | Throughput | Start load average |
| --- | --- | ---: | ---: | --- |
| Axial | +Z, 200,000 points | 0.783 s | 255,547 points/s | 32.43 / 22.52 / 15.19 |
| Axial | 30° about X, 200,000 points | 0.729 s | 274,489 points/s | 28.46 / 21.99 / 15.09 |
| Directional | +Z axis, 45° projection, 200,000 points | 9.549 s | 20,944 points/s | 27.80 / 21.32 / 14.69 |
| Push, both ends | Z = 8.75 mm, 4,000 fibres | 0.002 s | 2,571,246 fibres/s | 32.43 / 22.52 / 15.19 |
| Push, both ends | Z = 17.5 mm, 4,000 fibres | 0.157 s | 25,456 fibres/s | 32.43 / 22.52 / 15.19 |
| Push, both ends | Z = 26.25 mm, 4,000 fibres | 0.289 s | 13,858 fibres/s | 32.43 / 22.52 / 15.19 |
| Adaptive | +Z, 0.5 mm stepover, 178 guides | 3.902 s | 13,855 samples/s | 25.96 / 20.86 / 14.49 |

Both axial rows exceeded 150,000 points/s. The 45° locate row fell short
of 50,000 points/s. The adaptive run used a 0.010 mm finishing budget
with 0.003 mm for Contact and returned 54,065 samples from 107,608
locate queries. It finished within 10 seconds and reported 344 transition
brackets and 506 unresolved intervals. The dense comparison used
525,278 probes, including 160 in transition brackets, and measured a
maximum tip height of 0.002998 mm above the chord outside those brackets.

The axial and directional timing grids have 0.24 mm spacing. Push guides
span the mold along X, with Y distributed across its width. The adaptive
raster extends beyond the swept tool footprint. Its Y coordinates are
phased by 0.25 mm to avoid lying along exact lateral grazing lines.

## WP-10b review revision

| Workload | Time | Throughput | Start load average |
| --- | ---: | ---: | --- |
| Axial +Z, 200,000 points | 0.708 s | 282,376 points/s | 41.86 / 31.93 / 23.33 |
| Axial 30° tilt, 200,000 points | 0.840 s | 238,226 points/s | 36.22 / 31.04 / 23.12 |
| Directional 45°, 200,000 points | 2.703 s | 73,993 points/s | 41.59 / 31.71 / 23.20 |
| Directional 45°, isolated repeat | 2.251 s | 88,842 points/s | 16.48 / 24.14 / 19.56 |
| Push, Z = 8.75 mm, 4,000 fibres | 0.001 s | 3,699,138 fibres/s | 41.86 / 31.93 / 23.33 |
| Push, Z = 17.5 mm, 4,000 fibres | 0.018 s | 220,731 fibres/s | 41.86 / 31.93 / 23.33 |
| Push, Z = 26.25 mm, 4,000 fibres | 0.074 s | 54,407 fibres/s | 41.86 / 31.93 / 23.33 |
| Adaptive, whole mold at 0.5 mm stepover | 3.069 s | 17,616 samples/s | 41.59 / 31.71 / 23.20 |

The 45° cast exceeded 50,000 points/s in both runs. The batch reuses
neighboring casts' projected BVH candidates, ordered front to back.
Push fibres share the same candidate set when approached from opposite
ends. Both axial snapshots at both thread counts matched WP-10a again.

The adaptive raster returned 54,065 samples from 107,608 locate queries.
It reported 344 phase changes, 172 same-phase jump brackets and 334
unresolved grazing intervals. The dense comparison used 525,278 probes
and found a maximum of 0.002998 mm above the adaptive chord outside the
brackets. The adaptive run met the 10 s target using the 0.010 mm
finishing budget.

The original directional review probe found zero bad results in 14,312
casts across 4,000 seeds. A separate 20,000-seed run using multiplier
`0x632BE59BD9B4E019` found zero in 71,602 casts. The 1,000-seed adaptive
probe completed 893 guides and found zero `DEV`, `PHASE`, `LERR`, or
`AERR` diagnostics. It certified 222,820 intervals, reported 779 brackets
including 338 jumps, and left 7,918 intervals unresolved, including
6,937 grazing intervals.

## WP-10a profiling

A separate single-worker build instrumented the WP-10a source at
`99440a2` with timers around BVH traversal and sorting, candidate transforms,
and the narrow-phase loop. These runs used the same release settings and
grids. Platform process sampling was unavailable in the sandbox.

| Axis | BVH and sorting | Transform | Narrow phase | BVH candidates | Start load average |
| --- | ---: | ---: | ---: | ---: | --- |
| +Z | 5.963 s | 1.424 s | 10.471 s | 117,696,213 | 21.49 / 10.35 / 9.16 |
| 30° about X | 6.270 s | 1.307 s | 6.967 s | 158,669,102 | 26.91 / 12.03 / 9.78 |

The narrow phase accounted for 48–58% of instrumented runtime. BVH traversal
and sorting accounted for 33–43%.

## Axial byte regression

The baseline JSON contains every result in grid order. A byte-wise
comparison matched all four WP-10b snapshots to WP-10a. These SHA-256
digests apply at both 1 and 8 threads. The forced directional solver on
the same grids matched axial touch classification, with maximum absolute
parameter differences of 7.105e-15 mm at +Z and 2.931e-13 mm at 30° tilt.

| Grid | WP-10a SHA-256 |
| --- | --- |
| +Z | `49c1789130d29900988122b360242a4a06b7331054e524bd9efbdbe5ae11fe5f` |
| 30° about X | `4187c42878b17c1d90601029dcb843b17e9a5488026b91e12cb95bc5e57d6d12` |

Run the measurements one at a time to avoid competing for cores.

```sh
nix develop -c cargo test -p chipwise-contact --release --test locate_mold -- --ignored --nocapture --test-threads=1
```

Set `CHIPWISE_LOCATE_SNAPSHOT` to an existing directory to write the four
axial JSON snapshots. Snapshot output runs after the corresponding timed
region.
