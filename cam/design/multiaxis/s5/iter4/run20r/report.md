# S5 run 20r · Scalar retry history

**STOP.** The stock-scoped retry candidate retained every Bracket path and cut 1,632 same-family crossings from Mold L0/L1. Mold's scheduled reachable residue rose by 0.606 mm². This commit records the experiment and the failed coverage gate.

## Scheduled replay

Both binaries used scalar wavefront mode with `S5_VARIABLE_FRONT` unset, the same frozen section dumps under `target/s5`, and the run 15d posted-stock models. The independent replay measured reachable residue on the R/64 lattice and counted same-family cutting crossings from the final tagged paths.

| Sample | Same-family crossings, baseline → candidate | Reachable residue (mm²), baseline → candidate |
| --- | ---: | ---: |
| Bracket L0–L6 | 38 → 38 | 26.314 → 26.314 |
| Mold L0 | 2,337 → 2,295 | 10.195 → 10.714 |
| Mold L1 | 5,790 → 4,200 | 9.703 → 9.791 |
| Mold L2–L17 | 427 → 427 | 793.591 → 793.591 |
| **Mold L0–L17** | **8,554 → 6,922** | **813.4893 → 814.0957** |

All seven Bracket motion arrays, pass and lead tags, link tags, exceptions, finishing stretches and incoming transfers matched byte for byte. The Bracket L0–L2 trace and all seven level receipts recorded zero repeated-level refusals. Mold L0 added a net 59 fine raster cells of reachable residue and L1 added 10. The largest new four-connected patch was 11 cells beside the round pocket on L0, near (92.450, 46.300) mm in the independent replay chart.

Production camcheck passed for both binaries on Bracket and Mold. All four runs measured zero wrong-direction cutting, fed-link stock contact, entry violations, rapid collisions, omitted cut chords, omitted entry chords and unposted cut moves. The Bracket camcheck JSON matched byte for byte. Mold's posted cutting time was 1,804.146 → 1,799.064 s.

## Coupon matrix

| Cases | Tagged replays, baseline → candidate | Matching path and replay receipts | Expected exact-fit refusals, baseline → candidate |
| --- | ---: | ---: | ---: |
| 19 coupons × 8 variants | 152 → 152 | 152/152 | 8 → 8 |

The comparison covered base, rotate, shift, mirror, double, wall-plus, wall-minus and dump. Serialized motion and annotations, tagged replay metrics with timing omitted, and reach receipts all matched. The s-thin-floor-pocket inputs came from the closed-region coupon generator at `97de0bf2`, since `3b4ea93d` contains 18 fixtures. Both tested planners replayed the same generated s inputs. The combined coupon comparison is in `/tmp/s5-run20r/coupon-compare.log`.

## Retry scope

The candidate saved the scalar trial levels from each committed scalar pass under its component membership and the live fine stock state before the pass. It counted R/64 stock cells within cutter reach of the component's field sites, including the recent analytic sweeps. For fixed membership, committed sweeps only remove cells, so a count change detects a stock change within that footprint. The normal and finishing trial histories were independent. Committed passes still used the existing scheduled stock and motion certificates.

Two narrower footprints, the component's field cells and the marching-squares cells incident to the component, both preserved the Bracket motion and reintroduced three repeated-level refusals each on L0, L1 and L2. They had the same Mold L0/L1 prefix outcome, with crossings of 1,900 and 4,297 and residue of 10.986 and 9.756 mm². A footprint extending the whole field cells by cutter radius kept the tested Bracket prefix free of repeats and raised Mold L0 crossings to 4,261. The cutter-disc footprint in the table cleared the Bracket retry gate and still lost coverage on Mold. [Tested cutter-disc patch](cutter-reach.patch)

The focused wavefront suite passed four tests, with one existing frozen-section test ignored. The production and independent replay receipts are under `/tmp/s5-run20r/{baseline,discs}/wavefront-{bracket,mold}/`.
