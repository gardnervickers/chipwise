# Channel trials

A swept source racetrack supplies the ridge. The existing climb rails open its sides. At each end, the trial moves the centre of a circular machining arc along the ridge, discards the pre-cleared portions, and bisects the axial advance against the live-material chord certificate. It scales the engagement aim by the measured bottleneck width divided by the tool diameter plus one stepover. The width in stock coordinates is the cutter diameter plus the legal-centre width. Arc tessellation has a 0.02 mm sagitta bound. The existing checked terminal passes still inspect the remaining end stock. [Held & Pfeiffer (2025), §§2.4, 3.1 and 3.2](https://doi.org/10.14733/cadaps.2025.731-747)

| Sample | Approx. legal-centre width | Accepted circular arcs | Terminal result |
| --- | ---: | ---: | --- |
| Manifold L4 | 1.318 mm | 2 | Both arcs cut 0.520 mm near the north tip. The centres advance by 0.269 mm. The next north arc has no sustained right-side cutting. The south arc crosses a committed cut outside swept clearance at (84.841, 30.058). |
| Mold L11 slot | 1.530 mm | 0 | The closest rejected arcs cross committed cuts near (92.845, 20.401) and (81.155, 19.598). Four checked terminal advances remain. |
| Mold L13 slot | 0.290 mm | 0 | Arc starts overlap earlier cuts outside swept clearance near (80.983, 19.871) and (92.952, 20.128). The source and side rails remain. |

The first trial held a 3.03 mm radius and started its spacing bracket at the source endpoint. It failed to find a cleared tangent approach at all six ends. A complete centred circle in these slots could have a radius of at most 0.765 mm, below the 1.05 mm floor used for ordinary turns in these enclosed corridors. The retained trial sizes the working arc by that corridor scale and starts the bracket inside the swept raceway.

On Manifold L4, reachable residue falls from 27.650 to 26.446 mm². Cycle time rises from 13.558 to 14.812 s and lifts increase from eight to ten. Lateral p95 stays at 38.5° and spacing CV changes from 1.725 to 1.717. The gate misses stay the same. Independent replay records zero illegal or protected-overlap chords, zero left-side cutting and zero cut crossings. Both tip crescents remain visible. The same two northern cap advances also appear on Manifold L0, L2 and L3 where the section reuses the slot geometry.

To reproduce, symlink `target/s5/<sample>/level-<n>.json` into a separate level input directory. Plan with `s5 plan <input> <output> --fronts harmonic` and replay with `s5 compare <input> <output>` using the release binary. The after JSON records every accepted arc as `channel_trochoid` and unresolved end as `channel_trochoid_fallback`.
