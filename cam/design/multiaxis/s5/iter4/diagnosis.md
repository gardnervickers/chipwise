## Why run 8 emitted zero solved laps

The run 8 Manifold L5 probe has two legal centre-domain lobes. Their source entry radii are 3.000 mm. The Poisson solve used a 0.750 mm grid and set both the entry boundary and the protected walls to zero. The controller's **first** candidate in each lobe bypassed the grid and tried a full arc-length blend to the wall at phase 1. The ordinary per-chord engagement check stopped it before a lap could commit.

| Entry centre mm | First rejected chord end mm | Guard sample mm | Engagement | Over ceiling |
| --- | --- | --- | ---: | ---: |
| (24.92577, 28.96535) | (27.54922, 30.96384) | (27.57068, 30.87583) | 50.50° | 0.369704° |
| (59.08029, 45.03465) | (59.01698, 48.34917) | (59.01698, 48.34917) | 50.50° | 0.369704° |

The bisection skipped phases 0.5, 0.25, 0.125 and 0.0625 because it could find no closed inner loop containing the entry. The largest phases still containing one were 0.03125 of each solution's maximum. The left lobe then supplied two loops of signed areas +303.93 and −26.33 mm². The right lobe supplied +302.20 and −26.15 mm². The larger loop followed the wall and the smaller one surrounded the entry. At 0.0625, each lobe had one closed contour that excluded the entry. The low-phase structure therefore agrees with the two-loop hypothesis. Its inner branch ended before it could grow into a wall pass.

The first inner-loop blend in each lobe reached the sustained-load check. The check required 45% engaged length and 0.063 mm² of swept work per millimetre of path. At phase 0.03125 the results were 21.421% and 0.002376 on the left, and 11.012% and 0.000663 on the right. Shrinking to 0.0078125 reduced the engaged lengths to 9.808% and 9.845%. The exterior harmonic trial placed its first contour around the outer component at seed (52.000, 37.000). It found zero start stations with a legal and swept-clear disk at the cutter radius plus margin. [Per-attempt replay](probes/run8-manifold-l5.log)

Mold L11 reached a different failure before chord checking. Its two exterior protected centre rings have a minimum vector gap of 0.299502 mm, below the 0.750 mm pitch. Run 8 found no one-boss branch for either seed in ten connectivity bisections. Its last attempted interval was one part in 1,024 of the unit field. The centred raster could not expose the narrow gap. The earlier run 8 local pocket entries used the round and slot fallbacks.

## Laplace saddle and incomplete-trunk trial

Run 11 aligns a coarse lattice station inside the closest sub-pitch wall gap. It solves the complementary harmonic potential for numerical resolution near the wall. At Mold L11 chart (50.519780, 42.075439), the centre was 0.999999999929, the left and right nodes were 1.000000000000, and the below and above nodes were 0.999999999890 and 0.999999999827. Those opposite signs locate a discrete saddle. The shared branch must reach almost the wall potential before it separates. A synthetic two-boss test checks one contour immediately below its saddle and two above.

The incomplete-trunk variant certified 12 levels on Mold L11 and stopped at phase 0.416460. Trials reaching farther repeatedly crossed a committed cut near the stock edge. The lowest final trial failed near (53.0662, −5.0192). Keeping the partial trunk made subsequent distance cleanup leave 2,667.71 mm² reachable, against 419.48 mm² for run 9 and 170.89 mm² for the kernel. The final planner rolls back incomplete solved regions before it runs the original fallback. The phase traces, before–after pair and machinist image preserve the trial independently. [Trial metrics](probes/mold-l11-harmonic-trunk/metrics.json) · [Trace](probes/mold-l11-harmonic-trunk/trace.log) · [Machinist view](probes/mold-l11-harmonic-trunk/machinist-level-11.png)

The tables keep the geometric spacing CV. Bracket's only CV miss comes from its existing notch fallback, and the retained solved wall contours sample cutting tails at their seams. The incomplete trials mix trimmed field fronts with fallback cuts, so their spacing samples combine both kinds of motion.

Repeated release runs produced 50 after-path dumps. Only the measured planning and stage times changed. Paths, tags, notices, gaps and deterministic work counters matched in every dump.
