# S5 run 53b — Bracket native gate

**FAIL at native linking.** Run 53a fixes the original L0 landing and the tangent embedded chord immediately after it. With production `68b806cc`, the next embedded chord in L0 pass 2 fails the native stock certificate. The app refuses the operation and produces no complete canonical path to lower or post.

The adapter requests `StockLinking::Rolling`, `OrderingMode::AsPrepared` and `LinkOptions::prepared_roughing = true`. Floor-fed links stay in their prepared blocks. Every out-of-plane transfer becomes a native pass break. The seven spike dependencies pointed to the read-only production worktree for this run. The original `Cargo.toml` and `Cargo.lock` were restored byte for byte. The retained opt-in line requires the 53a API when building with `native-adapter`. The default build has no production adapter dependency.

[Temporary manifest and lockfile diff](/private/tmp/s5-run53b/cargo-pointing.diff) · [Actual operation outcome](/private/tmp/s5-run53b/live/outcome.json)

## Native lift handoff

Counts are within-level lifts. “Accepted” means the receiving block was accepted into the linked prefix. Native found a re-entry for pass 2 before checking its supplied fed chords, then refused the receiving block. The initial approach to pass 0 also passed. The six inter-level transfers were unreached and are outside the table.

| Level | Lifts handed off | Accepted | Refused at receiving block | Unreached |
|---|---:|---:|---:|---:|
| L0 | 26 | 1 | 1 | 24 |
| L1 | 28 | 0 | 0 | 28 |
| L2 | 26 | 0 | 0 | 26 |
| L3 | 9 | 0 | 0 | 9 |
| L4 | 9 | 0 | 0 | 9 |
| L5 | 7 | 0 | 0 | 7 |
| L6 | 0 | 0 | 0 | 0 |
| **Total** | **105** | **1** | **1** | **103** |

The direct native prefix replays link the first two prepared blocks and cover **1,857/1,857** source chords. Including sample 89 of pass 2 still links. Including sample 90 reproduces `CollisionUnresolved` from `check.rs::explicit_links_clear`. The diagnostic attached to the block names its start at chart (98.837267, −5.795174, −4.2), while the actual refused chord is earlier in the fed route than that diagnostic identifies.

| Pass-2 sample / source chord | Chart XY at Z −4.2 mm | Native prefix result | Remaining stock using only pass 0 | Remaining stock using only earlier cuts in pass 2 |
|---|---|---|---:|---:|
| 89 / 1954 | (7.710898, −4.157637) → (6, −6) | Accepted, including tangent exterior endpoint | 8.583–8.637 mm² | 0 mm² |
| 90 / 1955 | (6, −6) → (1.873162, −5.644124) | Refused, 4.142154 mm chord | 0 mm² | 0.973–0.982 mm² |

The radius is 6 mm. At the end of chord 1955 the blank face is **5.644124 mm** away, so the disc overlaps the original blank by **0.355876 mm**. That endpoint has no exact prior cut pose in the current block, and it fails the exterior endpoint proof. The fallback checks the full assembly against the native local stock snapshot. A scratch sweep against the committed first two canonical blocks returns **false** for the full assembly and **true** for the non-cutting assembly. It performs 6,252 scoped box queries and another 34 outside scope. The history-aware cylinder query returns **Unresolved** at the floor and at floor +0.0001 mm. A diagnostic disc grid found zero occupied centres out of 3,209 at each of nine heights from the floor to floor +4.1 mm. The grid supplies no clearance certificate.

A continuous true-radius capsule replay bounds remaining stock on the refused sweep at **0 mm²** from the ordered pass-0 cuts alone, and at **0 mm²** from all earlier cuts together. The native refusal therefore persists on the freshly replayed prefix despite the prior cut geometry clearing the sweep. The two adjoining chords exercise different proofs. Chord 1954 uses a same-block sweep and the blank exterior. Chord 1955 needs credit for the earlier block. The control’s independent decoded check also finds zero stock on both chords, at NC lines 1961 and 1962.

[Native prefix and swept-stock receipts](/private/tmp/s5-run53b/diagnostic-stock/diag.json) · [Continuous capsule bounds and stock witnesses](/private/tmp/s5-run53b/witness.json) · [Decoded control link details](/private/tmp/s5-run53b/control-strict/bracket-0.json)

### Production change spec

In `crates/chipwise-camcore/src/link/check.rs::Checks::explicit_links_clear`, add a fallback for a zero-stock-margin fed linear move in an opted-in, ordered prepared block with a constant-axis flat cutter. Use a continuous clearance certificate against accepted cutting history when the existing same-block/exterior proof and local stock sweep leave the cutting band unresolved. Use the history of accepted canonical cuts from `link/mod.rs::StandardLinker::link_once`, or a stock-view query that exposes equivalent exact interval coverage. The current `swept_stock_above` query leaves this case unresolved even with the history enabled.

The fallback should prove every point of the horizontal capsule that overlaps initial material has continuous removed Z coverage from the target floor to the top of material in the cutting band. A footprint at a different height cannot prove it. For overlapping witnesses, prove coverage by the union of accepted prior sweeps and the earlier accepted cuts of the current block. An unresolved footprint or axial interval remains a refusal. Keep the existing non-cutting assembly, fixed-scene, avoidance and rapid checks. Record no clearance from future chords, source chords removed by the resolver, or the rejected motion itself.

Regress the two adjacent Bracket chords and an equivalent small synthetic path. The tangent chord should still pass using same-block cuts. The following chord should pass using prior chronological cuts. Removing the earlier enabling history must refuse it, with the approximately 0.98 mm² exposed region as the Bracket check. Keep separate negatives for protected geometry, shank/holder and a real stock sliver. Re-run native lowering, posting, coverage, all six zero gates and strict geometry after the complete native chain succeeds.

## Posting and gates

Pinned camcheck was run on the matching **spike control**, using the seven live spike after-paths. It is an independent control for the submitted geometry. The refused native operation produced no program for these gates.

| Gate | Native chain | Spike control from the same run |
|---|---|---|
| Complete canonical toolpath and lowering/posting | Blocked at L0 pass 2 | Whole schedule reconstructed and posted by pinned camcheck |
| Omitted cut chords | Unavailable for full schedule | 0, with 37,562 of 37,562 cut chords posted |
| Omitted entry chords | Unavailable for full schedule | 0 |
| Engaged fed links | No native NC | 0 moves / 0 mm |
| Wrong direction | No native NC | 0 mm |
| Rapid stock collisions | No native NC | 0 |
| Entry violations | No native NC | 0 |
| Pinned production camcheck | No native receipt | **Exit 0**, SHA-256 `c99bad6e…6acc3` |
| Strict decoded geometry, 0.0001 mm tolerance | No native NC | **80/80** chosen fed legs decoded, 0 stock witnesses, 0 centre or protected excursions beyond tolerance |

The control had 25 raw centre excursions and one raw protected-radius excursion. The maxima were **0.000045244 mm** and **0.000021607 mm**, respectively. Maximum planned-to-decoded endpoint shift was **0.000068246 mm**. The exact-decimal audit gave no earlier stock-removal credit to the first absolute NC command. The independent timing trace matched the pinned receipt in all 12 compared fields.

[Pinned control log](/private/tmp/s5-run53b/control-camcheck.log) · [Pinned control receipt](/private/tmp/s5-run53b/live/after-camcheck.json) · [Strict decoded control](/private/tmp/s5-run53b/control-strict/summary.json)

## Time and worktree

The Bracket operation took **25.674 s** wall through native refusal, including **11.685 s** of wavefront planning and **12.888 s** of spike link certification across all seven levels. The CLI elapsed time was **26.63 s**. Native posting and production-cycle timing remain unavailable. The spike control posted at 147.157 s non-cutting.

The sole retained spike source change is the opt-in line in `cam/spikes/s5-front/src/native.rs`. The production worktree was read-only. The diagnostic adapter and run artifacts are in scratch. Builds and checks ran one at a time under `nice -n 15`, with Cargo jobs and Rust test threads capped at four and Rayon at one.

The spike worktree began at `ab0cccf0` and advanced to `4aa7a47d` during the run. The new commit adds only the integration-lane patch document. It changes neither spike nor production sources.
