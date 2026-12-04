# Residue attribution

The four assignments partition the scheduled-path replay from 22L10 with link choice enabled. The classification measures where stock remained relative to the areas transferred to each planner. The same footprints can contain effects from earlier passes, so the split gives spatial responsibility.

Wavefront receives the live stock in each regional handoff. The seam follows grid edges with live regional handoff stock on one side and stock cleared since the regional initial measurement on the other. The primary seam band includes points within one planning-cell pitch on either side. The wall finisher takes priority inside its live input mask. Wavefront gets the remaining points inside a regional handoff mask. Tracker gets the remaining points.

Residue and sliver areas use evaluator cell centres. Each four-connected sliver counts once under its plurality assignment, with ties resolved in the order seam, wall finisher, wavefront, tracker. Each cell's sliver area follows its own assignment. Wall samples use the midpoint of remaining wall thickness and contribute their along-wall length above tolerance.

| Sample | Source | Slivers | Sliver area mm² | Residue mm² | Wall over tolerance mm |
| --- | --- | ---: | ---: | ---: | ---: |
| Mold | Tracker | 67 | 157.526 | 342.545 | 309.022 |
| Mold | Wavefront fallback | 11 | 15.073 | 469.274 | 114.428 |
| Mold | Default wall finisher | 258 | 92.522 | 92.522 | 228.737 |
| Mold | Seam | 0 | 0.000 | 0.000 | 0.000 |
| Manifold | Tracker | 80 | 53.631 | 66.604 | 31.318 |
| Manifold | Wavefront fallback | 0 | 6.425 | 6.434 | 3.616 |
| Manifold | Default wall finisher | 448 | 143.525 | 969.223 | 288.267 |
| Manifold | Seam | 0 | 0.193 | 0.193 | 0.000 |

| Sample | Slivers | Seam within one pitch | Seam within two pitches | Any regional edge within two pitches |
| --- | ---: | ---: | ---: | ---: |
| Mold | 336 | 0 (0.0%) | 0 (0.0%) | 22 |
| Manifold | 528 | 0 (0.0%) | 0 (0.0%) | 96 |

Mold has zero slivers assigned to either seam band. Manifold has zero slivers assigned to either seam band.

The last column counts a sliver if any cell falls within two planning pitches of any regional handoff edge, including edges next to empty or protected space. Wall ownership does not filter this count.

Each level reconciled to the 22L10 link-choice-on sliver count and areas, wall length above tolerance, and counts of regional and wall handoffs.

[Per-level attribution](slivers-by-source.csv) · [Two-pitch sensitivity](slivers-seam-sensitivity.csv)
