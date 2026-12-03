# S5 run 15d entry timing

All times use the same production CycleSplit from decoded LinuxCNC motion. Entry rows count contiguous ramp and plunge moves. The immediately preceding vertical descent appears in the rapid or fed-link bucket and is shown separately. Distances are in mm and times are in s.

The posted replay checked 14 direct entry descents on Manifold and 13 on Mold. It recorded zero stock collisions on those approaches, zero entry violations and zero fed-link stock contact. Direct approach records include rapid motion for 13 Manifold entries and 11 Mold entries.

## Per-level entry timing

### Manifold

| Level | Kernel count / s | 15c count / s | 15d count / s |
| --- | ---: | ---: | ---: |
| L0 | 3 / 22.54 | 2 / 21.32 | 2 / 20.71 |
| L1 | 1 / 15.13 | 1 / 15.13 | 1 / 7.00 |
| L2 | 3 / 52.94 | 3 / 52.94 | 3 / 39.66 |
| L3 | 3 / 74.82 | 3 / 74.82 | 3 / 30.13 |
| L4 | 1 / 30.52 | 1 / 30.52 | 1 / 8.32 |
| L5 | 2 / 62.93 | 2 / 62.93 | 2 / 18.90 |
| L6 | 2 / 76.00 | 2 / 76.00 | 2 / 18.61 |
| L7 | 2 / 82.53 | 2 / 82.53 | 2 / 10.64 |
| L8 | 0 / 0.00 | 0 / 0.00 | 0 / 0.00 |
| L9 | 0 / 0.00 | 0 / 0.00 | 0 / 0.00 |
| L10 | 0 / 0.00 | 0 / 0.00 | 0 / 0.00 |
| L11 | 0 / 0.00 | 0 / 0.00 | 0 / 0.00 |
| **Total** | 17 / 417.40 | 16 / 416.19 | 16 / 153.97 |

### Mold

| Level | Kernel count / s | 15c count / s | 15d count / s |
| --- | ---: | ---: | ---: |
| L0 | 1 / 7.79 | 1 / 6.96 | 1 / 6.35 |
| L1 | 1 / 8.60 | 1 / 8.60 | 1 / 3.38 |
| L2 | 1 / 10.23 | 1 / 10.23 | 1 / 3.49 |
| L3 | 2 / 22.72 | 2 / 22.72 | 2 / 15.72 |
| L4 | 1 / 11.86 | 1 / 11.86 | 1 / 3.33 |
| L5 | 1 / 11.86 | 1 / 11.86 | 1 / 4.25 |
| L6 | 0 / 0.00 | 0 / 0.00 | 0 / 0.00 |
| L7 | 1 / 13.02 | 1 / 13.02 | 1 / 3.14 |
| L8 | 1 / 14.59 | 1 / 14.59 | 1 / 2.95 |
| L9 | 1 / 14.50 | 1 / 14.50 | 1 / 2.41 |
| L10 | 1 / 15.50 | 1 / 15.50 | 1 / 1.93 |
| L11 | 2 / 50.18 | 2 / 50.18 | 2 / 12.32 |
| L12 | 0 / 0.00 | 0 / 0.00 | 0 / 0.00 |
| L13 | 1 / 24.02 | 1 / 24.02 | 1 / 24.02 |
| L14 | 1 / 23.97 | 1 / 23.97 | 1 / 23.96 |
| L15 | 1 / 26.25 | 1 / 26.25 | 1 / 26.25 |
| L16 | 0 / 0.00 | 0 / 0.00 | 0 / 0.00 |
| L17 | 0 / 0.00 | 0 / 0.00 | 0 / 0.00 |
| **Total** | 16 / 255.09 | 16 / 254.26 | 16 / 133.50 |

Mold L13–L15 retain most of their original ramps and account for 74.23 s of the remaining entry time.

## Manifold entries

Rows pair 15c and 15d by posted floor endpoint within 0.002 mm. A range in the helix pitch column spans the native circular pieces of one entry. Straight sections of racetrack ramps contribute to the remaining entry time. Programmed entry feeds below come from the source of each decoded motion. The leading no-removal descent measures decoded sweep chords before the first chord with sampled removal at 0.25 mm replay spacing. Prefix time includes any initial motion above the blank. Clearance certification is recorded separately.

| Level | Floor XY | Start Z, 15c → 15d | Entry s (helix / rest), 15c → 15d | Pitch mm/turn, 15c → 15d | Feed mm/min, 15c → 15d | Leading no-removal depth below blank / time, 15c → 15d | 15d approach depth / rapid / feed |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: |
| L0 | 37.356, 37.000 | 0.40 → 0.03 | 10.23 (8.17/2.06) → 9.62 (7.35/2.27) | 0.92 | 714.14 | 0.00 / 0.70 → 0.00 / 0.05 | 10.07 / 0.20 / 0.01 |
| L0 | 84.447, 28.948 | 0.40 | 11.09 (0.00/11.09) | — | 714.14 | 0.00 / 0.02 | — |
| L1 | 37.356, 37.000 | 0.40 → -4.17 | 15.13 (13.06/2.06) → 7.00 (4.08/2.92) | 0.90 | 714.14 | 4.20 / 8.35 → 0.02 / 0.05 | 5.97 / 0.08 / 0.13 |
| L2 | 27.928, 28.965 | 0.40 → -6.76 | 16.76 (14.70/2.06) → 4.86 (2.45/2.41) | 0.98 | 714.14 | 6.80 / 12.02 → 0.02 / 0.05 | 8.56 / 0.08 / 0.17 |
| L2 | 62.080, 45.035 | 0.40 → -0.46 | 16.76 (14.70/2.06) → 15.38 (13.07/2.32) | 0.98 | 714.14 | 0.49 / 1.47 → 0.02 / 0.05 | 0.86 / 0.04 / 0.04 |
| L2 | 84.447, 28.947 | 0.40 | 19.41 (0.00/19.41) | — | 714.14 | 0.34 / 1.41 | — |
| L3 | 27.928, 28.965 | 0.40 → -8.38 | 24.93 (22.86/2.06) → 9.52 (7.35/2.17) | 0.93 | 714.14 | 8.40 / 15.47 → 0.02 / 0.05 | 9.78 / 0.07 / 0.18 |
| L3 | 62.080, 45.035 | 0.40 → -8.38 | 24.93 (22.86/2.06) → 9.52 (7.35/2.17) | 0.93 | 714.14 | 8.40 / 15.47 → 0.02 / 0.05 | 8.78 / 0.04 / 0.18 |
| L3 | 84.447, 28.947 | 0.40 → -7.72 | 24.97 (0.00/24.97) → 11.09 (0.00/11.09) | — | 714.14 | 7.73 / 13.89 → 0.01 / 0.02 | 8.12 / 0.04 / 0.18 |
| L4 | 84.447, 28.947 | 0.40 → -12.56 | 30.52 (0.00/30.52) → 8.32 (0.00/8.32) | — | 714.14 | 12.57 / 22.22 → 0.01 / 0.02 | 12.61 / 0.00 / 0.23 |
| L5 | 27.926, 28.965 | 0.40 → -12.57 | 31.46 (29.40/2.06) → 9.45 (6.53/2.92) | 0.96 | 714.14 | 12.60 / 22.22 → 0.02 / 0.05 | 13.97 / 0.07 / 0.23 |
| L5 | 62.080, 45.035 | 0.40 → -12.57 | 31.46 (29.40/2.06) → 9.45 (6.53/2.92) | 0.96 | 714.14 | 12.60 / 22.22 → 0.02 / 0.05 | 12.97 / 0.04 / 0.23 |
| L6 | 27.924, 28.965 | 0.40 → -16.77 | 38.00 (35.93/2.06) → 9.30 (6.53/2.77) | 0.97 | 714.14 | 16.80 / 28.88 → 0.02 / 0.05 | 18.17 / 0.07 / 0.29 |
| L6 | 62.080, 45.035 | 0.40 → -16.77 | 38.00 (35.93/2.06) → 9.30 (6.53/2.77) | 0.97 | 714.14 | 16.80 / 28.88 → 0.02 / 0.05 | 17.17 / 0.04 / 0.29 |
| L7 | 27.925, 28.965 | 0.40 → -20.96 | 41.26 (39.20/2.06) → 5.32 (2.45/2.87) | 0.97 | 714.14 | 21.00 / 36.16 → 0.02 / 0.05 | 22.36 / 0.07 / 0.34 |
| L7 | 62.081, 45.035 | 0.40 → -20.96 | 41.26 (39.20/2.06) → 5.32 (2.45/2.87) | 0.97 | 714.14 | 21.00 / 36.16 → 0.02 / 0.05 | 21.36 / 0.04 / 0.34 |

Native helix time went from 305.42 s to 72.68 s. Leading motion before the first sampled removal fell from 265.54 s over 149.70 mm below the blank top to 2.07 s over 0.61 mm. Including later no-removal chords, the corresponding time was 275.73 s before and 12.25 s after. Chords with sampled removal accounted for 140.46 s before and 141.71 s after. Sampled entry removal was 14,792.276 mm³ before and 14,792.276 mm³ after.

The 15c entries all started at Z +0.4. On Manifold the posted floor endpoints recur near (27.926, 28.965), (62.080, 45.035) and (84.447, 28.947) across successive depths. Each repeated entry descended again from the original air start. The central pocket still has separate entries for its two lobes at L2, L3, L5, L6 and L7. A single entry for that pocket still requires a certified at-depth route between its lobes. The straight-sided slot entry near (84.447, 28.947) descends 1.533, 1.467, 1.625 and 1.620 mm per full four-leg lap at L0, L2, L3 and L4 respectively in the 15c path.

[15c Manifold entry receipt](manifold-entry-15c.json) · [15d Manifold posted replay](manifold/after-camcheck.json) · [15d Mold posted replay](mold/after-camcheck.json)
