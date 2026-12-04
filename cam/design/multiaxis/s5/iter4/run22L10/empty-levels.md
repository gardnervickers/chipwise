# Tracker empty levels and low coverage

All eight levels with zero posted cutting sources already had floor-reaching entry motion. Five had adjoining cleared faces and a selected level, then refused every tracker start. The other three had fine stock left after entry and zero active centres on the tracker lattice. The sweep from the source entry accounts for the positive area coverage on all eight levels.

The trace covers the 20 levels that missed strict posted coverage or reached less than 90% area coverage in 22L9. Bracket cleared both thresholds on all seven levels. A logging-only scratch build at `686c78cc` replanned the full Mold and Manifold operations with width Auto, mending and bridges on, and the cleared-side turn off. The paths, pass and lead tags, link tags, incoming moves and reported gaps matched the archived 22L9 cycle plans on all 20 traced levels. Replay coverage uses each arm's own incoming stock. The planner's finer gap ledger and the independent replay use different stock models and area sampling. [22L9 whole-sample ledger](../run22L9/whole-levels.csv)

| Level | Stepdown mm | Tracker / wavefront coverage % | Initial components / active centres | Tracker / bite passes | Retirements | Floor entry points | Replay residue mm² |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Mold L4 | 0.600 | 73.68 / 80.63 | 1 / 101 | 0 / 0 | 1 | 46 | 90.80 |
| Mold L5 | 0.600 | 81.31 / 95.69 | 1 / 59 | 0 / 0 | 1 | 46 | 58.43 |
| Mold L7 | 0.600 | 89.64 / 95.43 | 8 / 32 | 0 / 0 | 8 | 45 | 28.67 |
| Mold L8 | 0.600 | 91.11 / 100.00 | 8 / 24 | 0 / 0 | 8 | 41 | 21.37 |
| Mold L10 | 0.600 | 95.72 / 98.31 | 0 / 0 | 0 / 0 | 0 | 27 | 6.84 |
| Mold L12 | 3.400 | 0.16 / 93.68 | 1 / 1497 | 2 / 4 | 1 | 0 | 3301.70 |
| Mold L14 | 0.150 | 98.22 / 98.68 | 0 / 0 | 0 / 0 | 0 | 5 | 5.11 |
| Mold L15 | 0.150 | 99.72 / 99.72 | 0 / 0 | 0 / 0 | 0 | 5 | 0.79 |
| Manifold L0 | 4.200 | 79.78 / 98.76 | 5 / 915 | 101 / 15 | 10 | 51 | 764.11 |
| Manifold L1 | 2.600 | 19.99 / 100.00 | 3 / 626 | 53 / 2 | 4 | 46 | 688.54 |
| Manifold L2 | 4.200 | 55.94 / 92.02 | 8 / 490 | 10 / 0 | 7 | 97 | 1239.98 |
| Manifold L3 | 4.200 | 55.97 / 91.76 | 8 / 490 | 10 / 0 | 7 | 97 | 1238.96 |
| Manifold L4 | 3.200 | 86.51 / 92.62 | 1 / 60 | 0 / 0 | 1 | 5 | 48.18 |
| Manifold L5 | 4.200 | 52.52 / 93.10 | 6 / 480 | 14 / 0 | 5 | 92 | 1166.27 |
| Manifold L6 | 4.200 | 52.79 / 93.01 | 6 / 480 | 14 / 0 | 5 | 92 | 1159.58 |
| Manifold L7 | 1.800 | 35.83 / 91.18 | 5 / 1195 | 0 / 0 | 5 | 92 | 1218.84 |
| Manifold L8 | 4.200 | 63.02 / 99.99 | 1 / 264 | 6 / 0 | 0 | 0 | 206.03 |
| Manifold L9 | 4.200 | 63.74 / 99.99 | 1 / 264 | 6 / 0 | 0 | 0 | 202.03 |
| Manifold L10 | 4.200 | 63.74 / 99.99 | 1 / 264 | 6 / 0 | 0 | 0 | 202.03 |
| Manifold L11 | 0.900 | 63.74 / 99.99 | 1 / 264 | 6 / 0 | 0 | 0 | 202.03 |

## Empty cutting levels

- **Mold L4 and L5.** Each had one banked Poisson component and a positive selected level. The tracker found zero exterior starts and the bite handoff refused its only candidate on scheduled direction. L4's exact wall had no swept-clear approach station. L5 also hit the minimum three-point radius on the full wall and lacked a certified approach on the split span.
- **Mold L7 and L8.** Each had eight banked Poisson components. All eight selected a positive level and refused the start. Each level's bite handoff logged one scheduled-direction refusal across its offers. The exact-wall attempts hit minimum radius, no certified approach and the finishing engagement ceiling.
- **Mold L10, L14 and L15.** Entry left 1,036, 3,903 and 3,432 planning-stock raster sites respectively. The (0.1R) centre lattice had no active site on any of the three sections. L10 and L14 offered exact wall spans that lacked a certified approach. L15's exact-wall skin filter found no eligible span.
- **Manifold L4.** A banked 60-site Poisson component chose a positive level. The tracker found no exterior start and the bite handoff rejected its only attempted target. Wall spans lacked a certified approach. The 3.2 mm stepdown provides a counterexample to an axial thickness cutoff.

The Poisson start search permits tangent and blend starts from exterior air, or continuation from an existing tracked seam. The reused closed-floor entry does not establish that seam. Wall offers can start from certified cleared stock inside the stock polygon. Auto chose Poisson on the banked empty components using its normal width rule. When no paired station defines a width, Auto still returns Poisson. The trace logged no undefined family or empty bracket on the 20 selected sections. Small components reached the tracker, including one-site components on Mold L8. The observed centre sampling limit on L10, L14 and L15 is distinct from the minimum material-removal count on a proposed pass.

The wavefront control recorded the existing thin-floor recovery on Mold L4, L5, L7, L10, L14, L15 and Manifold L4. Its rule measures lateral room between an entry rail and the legal wall. Mold L8 cut through the default front and wall path without a thin-floor recovery commit. The tracker called neither default recovery branch on these empty levels.

## Low coverage with lateral cuts

- **Mold L12.** The single banked Wall component started with 1,497 active centres. It made two tracker passes and four bite passes, then retired with 1,490 sites after a geometry refusal. The bite search at this level recorded two scheduled-load rejections and 22 candidates with no removal. One reachable patch accounted for 3,301.70 mm². The lead-in and level selector both ran.
- **Manifold L0–L3 and L5–L7.** The retirement ledger records the last tracker result per remaining component across 43 retirements. These include 20 station refusals, 11 scheduled-direction refusals, 9 geometry refusals and three components with no adjacent cleared face. The terminal bite handoff found no certified removing step on the banked retirements. The thin enclosed slot at L0, L2 and L3 had a valid replayed floor ramp, yet the lattice found no adjoining cleared face. The legal-centre slot spanned 1.318 mm at the retirement seed, less than the 1.5 mm lattice pitch. Only one column of 11 or 12 active centres fit. The source floor rails were 0.105 mm apart. The existing closed-component entry search returned no new access on each bankless visit. Across both full traces there were no fed-entry, helix-trial or relocation marks.
- **Manifold L8–L11.** Each level made six tracker passes and eliminated every active centre. Seven wall approach refusals per level left four or five principal peripheral patches, with 202–206 mm² independently replayed residue. A coverage check triggered only at tracker retirement would miss these patches and the no-active-centre Mold levels.

## The bank inside the thin slot

A scratch-only stencil probe sampled the same live floor stock in the intrinsic frame within one coarse pitch of the bankless component. A face counted when a fully cleared centre shared a legal lattice edge with an active centre. The probe made no additional cuts. Path and gap payloads matched the full baseline on the four-level prefix.

| Manifold level | Active centres at retirement | Clear faces at `0.1R` | Clear faces at `0.05R` | Clear faces at `0.025R` |
| --- | ---: | ---: | ---: | ---: |
| L0 | 12 | 0 | 110 | 218 |
| L2 | 11 | 0 | 108 | 214 |
| L3 | 11 | 0 | 108 | 214 |

The fine probe finds a physical bank provided by the existing ramp at all three levels. The bank disappears at the production sampling pitch because the clear rail fits between lattice columns.

Each retirement row identifies the component by its world-coordinate seed and site count and records the selected family, paired widths, bracket if reached and terminal refusal. Each final gap row carries the planner's region label where available, a representative world location and area. A fine stock patch can overlap several retired face components, as on Mold L7 and L8. These ledgers keep that many-to-many relation visible. [Level counts](empty-levels.csv) · [Field retirements](region-retirements.csv) · [Final residue patches](residual-regions.csv) · [Wall offers](wall-refusals.csv)
