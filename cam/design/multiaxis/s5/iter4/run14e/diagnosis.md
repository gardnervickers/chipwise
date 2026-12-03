# Leftover-field probes

Each image pairs the 14d and 14e planner probes at the same chart scale. Beige shows stock at the start of the region. Blue lines show sampled harmonic level sets, white rings mark far patches, and green lines show accepted cuts. Dashed curves and dots show trial paths and refusal points in the color of their reason. Purple shows earlier committed chords intersected by those trial paths.

The baseline refused 12 south funnel trials for crossings, first at (49.28, 7.22), and 17 north funnel trials, first at (42.56, 67.71). The candidate recorded zero crossing refusals. The Mold funnel shoulders are narrower than three tool diameters, so both use the channel rule. The south strokes advance into the funnel and the north strokes stay near the wide end. The boss-top and exterior bands use the wall finishers. On Manifold, engagement and swept-stock arrival refusals still concentrate around both shoulders. The far tips remain beyond the accepted arcs.

The table gives the first chart witness in millimeters for each remaining refusal family in each region. Counts on the images include retrials and wall attempts. These isolated planner probes precede the separate full-path chronological production replay.

| Candidate refusal family | Mold L11 witnesses | Manifold L5 witnesses |
| --- | --- | --- |
| arrival lacked a swept-stock certificate | north funnel (49.47, 77.72)<br>south funnel (47.77, 12.60) | left lobe (20.78, 29.76)<br>right lobe (55.28, 43.60) |
| arrival or initial clear link lacked a swept-stock certificate | north funnel (42.51, 74.49)<br>south funnel (50.63, 26.71) | exterior wall band (108.81, 75.71)<br>left lobe (28.73, 30.57) |
| engagement above finishing ceiling | boss-top band (34.26, 62.72)<br>south funnel (50.61, 29.22) | left lobe (30.76, 28.10)<br>right lobe (60.80, 50.28) |
| engagement above normal ceiling | north funnel (49.75, 74.59)<br>south funnel (46.76, 15.24) | left lobe (30.73, 28.14)<br>right lobe (61.79, 49.56) |
| material intercepted on the left | north funnel (38.46, 62.95)<br>south funnel (49.05, 12.19) | left lobe (30.50, 25.79)<br>right lobe (59.43, 50.66) |
| no clear tangent start on trimmed harmonic front | north funnel (48.86, 49.91)<br>south funnel (50.64, 32.46) | left lobe (34.24, 23.34)<br>right lobe (59.13, 27.87) |

- Mold L11 probes. [South funnel](probes/mold-l11-south-funnel.png) · [North funnel](probes/mold-l11-north-funnel.png) · [Boss-top band and perimeter](probes/mold-l11-boss-top-band-and-perimeter.png)
- Manifold L5 probes. [Left lobe](probes/manifold-l5-left-lobe.png) · [Right lobe](probes/manifold-l5-right-lobe.png) · [Exterior wall band](probes/manifold-l5-exterior-wall-band.png)

To regenerate the pictures, set `S5_LEFTOVER_PROBE` to a fresh JSONL path for each isolated planning run. Combine the two sample logs per revision, then call `render_probes.py BASELINE OUTPUT --candidate CANDIDATE` with `rsvg-convert` on the path or provided via `--rsvg-convert`. [Probe renderer](render_probes.py)
