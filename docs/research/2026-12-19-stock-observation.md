# Which part of the cutter meets stock?

[Blind caller review](../kernel.md#blind-caller-review) at `fc95ae384`, 19 December 2026. This standalone Rust experiment left Chipwise’s planners unchanged. The prototype could express both new decisions, but finding contact near a cutting edge pushed too much geometric work back onto the caller.

## What the designer knew

[Adaptive](../../crates/chipwise-roughing-adapter/src/native/prepared.rs) needs air above the allowed stepdown up to the end of the flute. [Finishing](../../crates/chipwise-camcore/src/link/finish_stock.rs) can inspect a smaller central radius up to the stock top. Both read one immutable incoming snapshot.

The prototype asked about one cylindrical band along a straight tip move with a constant axis. It returned the query, precision and one of three answers. Air required exclusion over the entire sweep. Material required a point strictly inside the requested band and stock at a recorded pose. Otherwise the result was unresolved. A box covering each interval could prove exclusion. The midpoint pose offered an interior sample at the center of the overlap between the cutter box and stock bounds.

## Previously hidden controls

An examiner recorded these decisions before design. A new implementer saw the frozen consumer contract and requirements. Both callers passed six cases each with a provider for unions of boxes, including rotated and inconclusive cases. Use these as visible regressions now.

All lengths are mm. Move the tip from (0, 0, 0) to (12, 0, 0) with axis +Z and radius 1.

- **First contact.** Check heights [1, 3]. A box spanning X [8, 9], Y [−0.2, 0.2], Z [1.5, 2.5] first touches at X 7. Add a second box with X [4.25, 4.35] and the same Y and Z. First touch moves to 3.25. Require a bracket at most 0.25 wide, certified air before it and a material witness at its upper end. An arbitrary later hit is insufficient.
- **Interrupted wall.** At X 3 and 9, check heights [0.5, 1.5] and [4.5, 5.5] for material with air throughout [2, 4]. Cubes of side 0.4 centered at (3, 0, 1) and (3, 0, 5) qualify together. Move the upper cube to (9, 0, 5) and neither station qualifies. Require both hits and the gap at the same pose. A missing gap certificate leaves the first case unresolved.

## What broke the apparent success

Expanding only the reported bounds of the first box by 0.25 made the lead-in caller unable to localize the same contact. The stock stayed identical. The looser enclosure moved the sample away from the leading edge. Inside a channel the tool center can stay in air a full radius after the leading edge meets a wall.

To reproduce that distinction, use solid slabs spanning X [−10, −3] and [3, 10], both covering Y [−20, 20] and Z [−1, 7]. Start at the origin and inspect heights [0.5, 2.5] along the move to (±6, 6s, 6h). Test radii 0.35, 0.75 and 1.25, slopes s of 0, 0.4 and 0.9, and rises h of 0 and 0.12. Repeat in the six signed cardinal frames. The first contact fraction is (3 − radius) / 6. At a requested bracket width of 0.2, the original caller localized **0 of 216** contacts. All 216 returned unresolved with a later witness.

A follow-up caller located **216 of 216** by asking about tiny cylinders aimed at off-center points. It checked each witness against the original tool pose and kept the original air proof. The median case used 258 queries. This exposed a missing capability. A stock provider should be able to search the requested volume for a witness without the caller synthesizing other tool axes.

Separately, native dexel occupancy supplies no interior distance for an occupied point. The strict prototype therefore returned no positive witnesses on 228 occupied sweeps. In a limited test with a known solid box and recorded linear flat-tool cuts, distance from the blank boundary and the enclosing boxes of all accepted cuts supplied conservative interior evidence. The wall caller then recognized the layers after cutting a slot and stopped reporting them after removing one layer. The lead-in bracket of 0.25 remained unresolved at 0.1 stock spacing even with the follow-up caller.

These are observations on specific stock models. A sampled hit, a strict interior witness and proof of air support different decisions. Preserve those distinctions in the next design and test it with fresh callers.

## Production follow-up

The [stock provider](../../crates/chipwise-stockview/src/clearance/sweep/band.rs) now searches the original swept band for a witness. The [channel caller](../../crates/chipwise-stockview/tests/cutting_band.rs) localized all 216 first contacts within 0.2 mm using only subranges of that move. A witness still establishes contact at one pose. The caller separately proves the earlier part of the move clear. The search has a fixed limit and can return unresolved.

A second check used a 1 mm dexel grid and a 1.5 mm radius cutter centred at (−1, −1) beside a blank beginning at (0, 0). The cutter reaches the corner. A clearance check at stock resolution accepted the move even with an occupied point inside it. The whole-band query now includes the stock sampling allowance when it tests clearance. [The two policies](../../crates/chipwise-stockview/README.md#choosing-a-stock-query) remain separate so a caller can specify which answer it needs.
