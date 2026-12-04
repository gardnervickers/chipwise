# S5 run 51 · Live Bracket roughing adapter

Base `786d8920`. The adapter regenerated all seven Bracket inputs from STEP and the same default one-operation job recipe as the production `section_dump` test. **Native Bracket is blocked at the second pose block.** The saved spike schedule omits the two supplemental floors and the native link chain refused an explicit connection. The output directory contains preview evidence and a structured refusal.

## Build and interface

`s5 plan-native <step> <out>` is available with Cargo feature `native-adapter`. The command registers a replacement roughing `NextPlanner` in an isolated registry. The normal job planner still resolves the operation, cutter, feeds and `OperationFrame` and supplies a live `PatternCtx` through its chain. There is no server or production source change.

The thin planner interface is `LevelPlanner::plan(&self, level: &Level, incoming: &ClearedColumns) -> Result<Planned, String>`. Inputs are one live section/level in physical chart millimetres and the immutable prefix of each candidate's chronological stock. Wavefront is the current implementation. A Tracker implementation can occupy the same slot. The driver carries one mutable stock forward after `certify_links_with_choice(…, Some(true))`. The typed link choice leaves the existing CLI's flag handling intact.

`PlanarLevels::with_features`, `LevelFamily::levels/section/floor_sections` supply base and supplemental floors, bore reservations, edge classes and live stock/protection/approach/wall domains. Polylines use the dump's 0.01 mm chord error and carry the native region's chord and grid bounds. The stock seed is the entire occupied chart enclosure from `StockView::clearance_bounds`. An enclosure alone provides zero clearance credit inside it. The adapter submits whole-blank planar roughing and uses the spike's live entry search. Production's adaptive entry fitter is private, and its native checked linker supplies clearance approaches at pose-block boundaries. No frozen motion was supplied to the adapter.

`Pass::Poses` carries the part-frame cuts, native fed entries and planar fed links. The adapter applies the resolved chart transform once and records source level/chord ranges for each native pass plus the exact clearance legs at boundaries. Rapids, retracts and axial clearance legs leave an explicit pose block. Native `OrderingMode::AsPrepared` and rolling stock retain the input sequence and govern boundary transfers. Paste-in minima and certificate reuse across the two linkers require additional native support if the native chain cannot accept the supplied geometry. The driver emits a diagnostic preview and has no NC export command.

[Adapter entry and driver](../../../../../spikes/s5-front/src/native.rs) · [Live level inputs](../../../../../spikes/s5-front/src/native/inputs.rs) · [Native poses and provenance](../../../../../spikes/s5-front/src/native/poses.rs)

## Live against frozen inputs and output

All six section polyline fields and the entire ordered edge arrays matched exactly on all levels. The frame and stock model also matched the frozen fixture, including the 6 mm radius, 40 mm flute length, 1.7999963565 mm stepover, and 4,999.9952 and 714.1416 mm/min cut and entry feeds. L0 starts from the same solid stock enclosure. Later levels carry different actual swept prefixes because the two plans differ.

The resolved maximum is **45.572996°**. The live aim is **36.458397°**, with **40.104236°** normal and **45.572996°** finishing ceilings. The historical dump supplies 45.572996° as the spike's aim. Leaving that value at the aim would exceed the user maximum under the spike's existing multipliers. The live run also has no frozen entry or arrival anchors. L0 arrived from open air and emitted no plunge or ramp. Every full planner input therefore differs. The exact matches below are directed XYZ chords with the same move kind, counted with multiplicity. The frozen comparator used this branch's unmodified spike with `S5_LINK_CHOICE=1` on the Bracket dump.

| Level | Top → floor mm | Source | Edges open / closed | Frozen → live source descent chords | Section geometry | Frozen → live cut chords | Exactly shared cuts | Live omitted cuts |
|---:|---:|---|---:|---:|---|---:|---:|---:|
| 0 | 0 → −4.2 | Base | 4 / 387 | 1 → 0 | Exact | 9,504 → 14,603 | 743 | 0 |
| 1 | −4.2 → −8.4 | Base | 4 / 289 | 0 → 0 | Exact | 9,859 → 14,861 | 726 | 0 |
| 2 | −8.4 → −10.8 | Floor | 4 / 277 | 0 → 0 | Exact | 4,617 → 0 | 0 | 6,760 |
| 3 | −8.4 → −12.6 | Base | 4 / 246 | 0 → 0 | Exact | 2,776 → 6,008 | 305 | 0 |
| 4 | −12.6 → −16.8 | Base | 4 / 243 | 0 → 0 | Exact | 2,869 → 5,394 | 307 | 0 |
| 5 | −16.8 → −17.8 | Floor | 4 / 233 | 0 → 0 | Exact | 2,933 → 0 | 0 | 2,548 |
| 6 | −16.8 → −19.8 | Base | 4 / 413 | 0 → 0 | Exact | 1,358 → 2,339 | 748 | 0 |

The first refused arrival on L2 was at chart (96.815728, 88.035329) and on L5 at (122.493019, 85.153540). The live local floor targets begin at depth where the scheduled cutter disc still meets stock. The frozen CLI can extend an exterior supplemental floor back toward air using `can_approach_open_floor` and `admit_open_floor_stock`. Its trigger depends on a floor-level rapid in the frozen source and cannot be carried over as a live proof. The first live arrival must be built and certified across the remaining exterior stock. The adapter does not substitute a frozen entry or mark that column clear.

[Per-level geometry, path hashes and chord differences](/private/tmp/s5-run51/diff.json) · [Source omissions and witnesses](/private/tmp/s5-run51/live/after-camcheck.json)

## Gates and timings

| Bracket check | Result |
|---|---|
| Engaged fed links | 0 moves / 0 mm |
| Wrong-direction cutting | 0 mm |
| Rapid stock collisions | 0 |
| Entry violations | 0 |
| Planned cuts omitted by spike | **9,308** on L2 and L5 |
| Planned entries omitted | 0 |
| Pinned decoded coverage | All 43,205 exported cuts decoded, zero further omissions. The two empty floors fail schedule coverage. |
| Pinned production camcheck | Exit **101**, both supplemental floors missing, with cut omissions |
| Native chain | Refused at the L0 pass-1 re-entry. Native coverage and native posted gates are unavailable. |
| Strict decoded audit of selected spike fed legs | 100/100 mapped, zero stock witnesses, 0 centre or protected excursions beyond the common 0.0001 mm tolerance. |
| Default legacy CLI | **7/7** Bracket after-path artifacts identical after stripping clock fields, both with the adapter feature enabled and with it absent, versus the frozen executable. |
| Focused test | Explicit floor feed keeps both supplied endpoints and feed, and axial clearance creates a transfer boundary. Passed. |

Observed native adapter wall time was **247.137 s** including the unsuccessful native chain, plus **0.444 s** for STEP and job setup. Spike planning took approximately **22.995 s** and chronological link certification **223.113 s**. The two empty floors alone account for **197.761 s** of link certification. The frozen links comparator took **49.99 s** wall time for the whole Bracket schedule. Plan time is report-only. Pinned replay's apparent cycle improvement excludes two missing floors and is not an acceptance result.

[Native refusal](/private/tmp/s5-run51/live/outcome.json) · [Pinned camcheck log](/private/tmp/s5-run51/camcheck.log) · [Default parity with adapter compiled](/private/tmp/s5-run51/default-parity.json) · [Default parity with feature off](/private/tmp/s5-run51/feature-off-parity.json)

## Native refusal and relay

The first native trial supplied a withdrawal labelled `Link` in the spike's first block. The only fed link in that block was source chord 2940, chart (127.680893, 41.687785, −4.2) → (127.680893, 41.687785, 0.05). `Pass::Poses` accepted the shape, but `chipwise-camcore/src/link/check.rs::explicit_links_clear` could credit neither an identical cut chord nor a constant-depth footprint to this vertical leg. Its fallback queries the current native stock snapshot before the block's cuts and refused it. The adapter now hands axial clearance legs to the native linker as transfer boundaries, while retaining the source geometry in the receipt.

A second native replay preserved the same spike cut schedule and moved axial clearance to the native boundary. It reached pass 1 and refused at `links.rs::connect` with `NoAdmissibleEntry`. The requested source lift is L0 chords 2940–2942. It feeds out from (127.680893, 41.687785, −4.2) to Z 0.05, rapids across to (−2.501452, 88.504453), then feeds back to Z −4.2. That landing is [−64.501452, 46.504453, 21.8] in the part frame, at the start of source cut chord 2943. The landing disc extends 0.848 mm into the original blank's XY projection, so it needs chronological clearance evidence. The spike certified the fed descent. The native chain received only a target after splitting at the rapid and clearance legs and could not certify its own re-entry. This is the first native transfer boundary that loses the requested route. It occurs before the later planar fed connections can be validated natively.

The current `Pass::Poses` accepts compensated-off fed links after its first sample. It rejects embedded rapids and retracts during resolution, and its native explicit-link certificate cannot carry the vertical segment in the first raw mapping under the sampled stock it checks. A checked inter-pass transfer input would need to carry the complete three-leg spike connection, the two adjacent part-frame poses and chronological stock identity through the native assembly/fixture/stock checks. The experiment stops at that boundary. Replacing the supplied descent with an unchecked move or relaxing the native check would invalidate the result.

The strict audit re-used the pinned timed-origin build, which matched all 12 compared pinned camcheck receipt fields. It checked exact raw post decimals for 100 selected floor-fed legs in the seven-level replay. Raw excursions appeared on 11 legs at the centre boundary and one leg at the protected radius. Their worst values were **0.000051389 mm** and **0.000034497 mm**, inside the shared tolerance. The maximum endpoint change was **0.000070042 mm**. The first absolute NC command has no preceding pose in the file, so this audit credits it with zero removed stock. The check covers the later selected fed legs. The cut coverage and native-start failures remain.

[Replay refusal after axial handoff](/private/tmp/s5-run51/native-replay/outcome.json) · [Strict decoded geometry](/private/tmp/s5-run51/strict-final/summary.json)

## Box handoff

1. Provide a checked within-level transfer carrier or equivalent hook through native linking. Retain source chords 2940–2942 exactly on the Bracket replay and require the native chain to certify the landing. At the same time, keep between-level transfers under the native linker. Verify that planar links, cuts and entries all survive canonical and decoded motion with provenance.
2. Build a live approach for the supplemental exterior floors, using open-edge geometry plus scheduled stock proof to reach each floor before removing its shelf. Recheck the two blocked L2/L5 arrivals first, then require complete Bracket coverage and all six zeros.
3. Plug Tracker into the one-level interface after the stock/transfer contract is proven. Run the three production schedules, independent replay, full coupon coverage, and default parity on the Box. Keep plan time and native-versus-spike link timing in the receipts. This run exercised only Bracket and one focused unit test under the Mac caps.

No files under `crates/` were edited. The literal scan found zero fixture-number, sample-name or level-identity matches in added Rust code. Whitespace checks passed. The new files are `src/native.rs`, `src/native/inputs.rs` and `src/native/poses.rs`. Supporting changes are the feature/dependency and lock entries, feature-gated CLI dispatch, and the explicit link-choice parameter in `plan/motion.rs` and `plan/link/choice_commit.rs`.
