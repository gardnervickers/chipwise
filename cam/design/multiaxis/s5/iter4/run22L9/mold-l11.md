# Mold L11 station gap

Width-based Auto left **402.337 mm²** in its largest station gap. The **523.775 mm²** figure in the brief was measured on the archived 22L8 Rate arm. On the independent section replay, Auto left 460.055 mm² of reachable stock in total and posted all 8,319 intended cuts. The tables here use the planner's connected R/64 residue raster, with 0.09375 mm pitch. [Whole-operation level ledger](whole-levels.csv)

![Mold L11 remaining stock, retirement seeds and earlier floor cuts](mold-l11-gap.png)

## Width-based Auto

The principal gap belonged to retirement C15, at visit 261 with 33 remaining active sites. C15 accounts for four final connected patches totaling 402.390 mm². The main patch accounts for 402.337 mm² and the three small ones together account for 0.053 mm².

The tracker itself refused the geometry, then the two dry stepper searches repeated the same set of offers. Per search, six of twelve viable clear-face normals generated a target lane with no legal station. The six other tangent approaches left the legal centre domain before finding air. An exact retrace reached a different station, but its three sampled first chords removed no stock. The first-step load, climb and access rejection counts for C15 were all zero. This is a failure to reach a removing start with the available station construction and headings.

The 5.027 mm² patch at C14 had three target lanes with no legal station. The 55.934 mm² patch at C17 had no adjoining cleared face and never offered a station. Four unreachable footprint patches outside that slot total 24.293 mm². The component ledger assigns each connected patch its area and blocking witness. The retirement ledger gives the actual failed-offer counts, including section and scheduled load, climb and access. Refusal counts describe offers and can overlap by area. [Components](mold-l11-components.csv) · [Retirements](mold-l11-retirements.csv)

## Original free-heading probe

The read-only 33c search from `a14b897d` ran from the actual C15 retirement cursor against the 21,338 captured chronological stock insertions, with the 45,777-cell target and the original exact-sweep routing. The probe cleared **0.000 of 402.337 mm² in 0 strokes**. Point 25,488 was a Link and had no matching pass-commit tag. The original probe requires a continuous cut suffix at its commit pose, so it offered zero stations. An independent mask replay confirmed all target cells remained. This measurement tests the original routing at that pose. The result is specific to that retirement pose. [Independent probe receipt](mold-l11-probe.json)

The diagnostic planner replayed L0–L11 and matched the whole run's emitted paths, pass and lead tags, gaps and finishes. The probe adapter preserves the original archive's heading search, load and climb checks, allowance budget and exact retrace. It replays the tracker prefix and enables the probe only at the retirement cursor. [Scratch trace patch](retirement-trace.patch) · [Scratch probe adapter](retirement-adapter.patch)

The 404 geometrically bordering floor vertices from earlier passes were outside the original probe's available cut suffix. The preceding commit was 270 chords and 257.056 mm of travel earlier, across a retract, rapid and plunge. The link immediately preceding the retirement cursor had no exact previously swept cut edge to reverse onto.

## Archived 523.775 mm² gap

The read-only Rate control at `d60136bf` reproduced the archived paths and gap data on all twelve prefix levels. C3 retired on visit 55 with 77 active sites. The C3 witness classified 1,081.556 mm² of connected live stock at retirement. Subsequent cuts reduced and split it, leaving a 523.775 mm² final patch and two small ones totaling 0.044 mm².

Per dry search, four of twenty viable clear-face normals had no legal target station, and sixteen tangent approaches left the legal domain before reaching air. Both dry searches repeated those offers. No candidate reached an access, first-step load or climb test. The separate 55.934 mm² patch again had no adjoining cleared face. [Historical stock view](mold-l11-rate-gap.png) · [Historical raster components](mold-l11-rate-components.csv) · [Historical retirement offers](mold-l11-rate-retirements.csv)

The largest Auto and Rate final masks share 387.202 mm² of raster cells. The Auto mask has 15.135 mm² outside that intersection, and the Rate mask has 136.573 mm² outside it.

## Probe results by target

Each target used its own exact retirement stock and pose. For the historical gap, the probe scored the 59,594 cells that remained in the final 523.775 mm² patch and were already present at C3 retirement.

| Target | Area mm² | Original stations | Strokes | Cleared mm² |
| --- | ---: | ---: | ---: | ---: |
| Auto principal patch | 402.336914 | 0 | 0 | 0 |
| Auto C14 patch | 5.027344 | 4 | 5 | 1.441406 |
| Auto next measured station patch | 0.184570 | 4 | 1 | 0.149414 |
| Auto two-cell station patch | 0.017578 | 6 | 0 | 0 |
| Archived Rate principal patch | 523.775391 | 0 | 0 | 0 |

The two successful small Auto probes restored their original cursor poses with exact swept retraces. The two-cell patch was below the original four-cell minimum. The historical main gap's actual cursor was a Retract 10.2 mm above the floor and offered zero stations. [Probe counts and independent replay receipts](mold-l11-probes.csv)
