# S5 run 56 — prepared connectors and chronological audit

## Production path

The experimental pattern supplies a `PreparedStream` containing operation and tool IDs, a single fixed axis, and the ordered `PreparedLeg` list in part-frame millimetres. Each leg has endpoints, feed, original move kind, explicit removal or travel intent, and `PreparedSource` (level, pass, chord). An axial descent with travel intent keeps the planner's entry feed and becomes a canonical fed `Link`, so the stock replay does not treat it as a cutting plunge.

- `pattern.rs::Pattern` exposes the opt-in pattern hooks for the stream, its posting step, and the audit receipt. `chipwise-cam/src/engine.rs` selects the prepared pipeline and reinstates replayable dexel seeding when there is no prior operation stock.
- `pipeline/mod.rs` dispatches to `pipeline/prepared.rs::finish` before ordinary pass resolution. The prepared path requires check-only geometry. `link/prepared.rs::PreparedStream::assemble` checks ownership, unique provenance, continuity, feed and move intent, and emits exactly one canonical span per input leg. The prepared path does not invoke the route chooser.
- `pipeline/prepared.rs::audit` checks the fixed scene, gouge, machine reach and chronological local stock. The assembly sweep checks non-cutting components for intended cuts, and travel also checks the cutter. The audit commits each verified chord into a private dexel successor using a budget scaled to the caller's **0.0001 mm** posting step. It uses a shadow cut for an inconclusive local fed-travel sweep after a clear continuous check. When replay removes no material, the next query can reuse the predecessor's occupancy. A violation or unresolved check returns no operation toolpath.
- Refusals use `PlanErrorKind::CollisionUnresolved` at `Stage::Linking`. The error carries the owning operation and part-frame pose, and the message gives level, pass, source chord, zero-based move index, original kind, reason and witnessed depth when available. A signed-clearance assembly witness is also attached to the native error.
- `PreparedStream::verify_decoded_coverage` matches each source span to the independently decoded line trace. The spike's post harness calls it before writing NC and also checks the standard posted replay and fidelity gates. The focused loss regression supplies a decoded stream with one source chord omitted and verifies refusal.

The production diff is **9 files, +848/−3**, including 231 added regression-test lines. The prepared stream and audit implementation is isolated in new modules, with no changes to `link/check.rs`, `links.rs`, `entry.rs` or `options.rs`.

Production starts at `a324601a`. It carries none of the retired run 53–55 exterior endpoint, committed fed-history and early retry, or axial-floor and station-identity proofs. The Run 55 option is absent. The dexel initialization is the only carried behavior.

### Focused validation

All jobs ran serially under `nice -n 15` and `caffeinate -i`. Cargo used four build jobs and four test threads. The planner used one Rayon thread. Cargo commands used `nix develop -c cargo test --offline --locked --release -j 4` followed by the arguments below.

| Arguments or command | Result |
|---|---:|
| `-p chipwise-camcore --lib link::` | 32 passed |
| `-p chipwise-camcore --test link_entries --test link_clearance --test link_audit --test pipeline_review_link` | 44 passed, 1 timing test ignored |
| `-p chipwise-camcore --test link_audit prepared_` | 5 passed |
| `-p chipwise-cam --lib engine::roughing::` | 13 passed, 8 ignored including the temporary capture helper |
| `-p chipwise-cam --lib engine::roughing::tests::run53_default_bytes -- --ignored --exact --nocapture` | 1 passed on base and candidate |
| `-p chipwise-gcode --test fixtures` | 2 passed |
| `-p chipwise-cam --test operation_catalog --test operation_kind_literals` | 3 passed |
| `nix develop -c python scripts/generate-rust-feeds-fixtures.py --check` | Exit 0, 311 cases matched |

The prepared tests cover a cut followed by a non-removing link, refusal without that cut, atomic refusal after a clear prefix, a disconnected transfer, swept fixture and holder contacts, and a source chord absent from decoded motion. The default-strategy plan JSON, toolpath JSON, and posted NC for adaptive and pocket on Bracket, Manifold, and Mold are **18/18 byte-identical** with `a324601a`. The temporary capture helper was restored. The added production lines contain no fixture-literal matches.

[Commands](/private/tmp/s5-run56/focused.sh) · [Prepared tests](/private/tmp/s5-run56/focus-prepared.sh) · [Base capture](/private/tmp/s5-run56/base.sh) · [SHA-256 receipt](/private/tmp/s5-run56/parity.json) · [Fixture grep](/private/tmp/s5-run56/literal-grep.txt)

## Bracket native gate

**FAIL at the chronological audit.** The prepared adapter assembled 38,644 moves over seven levels. The audit rejected the whole operation at the first fed withdrawal. No native canonical path or NC was written. Consequently decoded coverage, pinned production camcheck, the six zero gates and the 0.0001 mm strict decoded check were unavailable for this candidate.

| Level | Audited | Clear | Contacts | Unresolved |
|---|---:|---:|---:|---:|
| L0 | 1,771 | 1,770 | 1 | 0 |
| L1 | 0 | 0 | 0 | 0 |
| L2 | 0 | 0 | 0 | 0 |
| L3 | 0 | 0 | 0 | 0 |
| L4 | 0 | 0 | 0 | 0 |
| L5 | 0 | 0 | 0 | 0 |
| L6 | 0 | 0 | 0 | 0 |

The refusing move is L0 pass 1, source chord **1771**, canonical index **1770**, a non-removing fed `Link` at **4,999.995 mm/min**. At chart **(127.823019, 41.853651)** it withdraws from Z **−4.2 to 0.05 mm**. The stock cutter check reported **0.930117201 mm** of contact at part-frame tip **(65.823019, −0.146349, 21.8) mm**. The fixed scene, part gouge and stock shank/holder sweeps had passed. The thresholds were unchanged after refusal.

The previous move, source chord 1770, is a material-removing cut ending at the exact departure centre. Its nominal 6 mm radius disc and 40 mm cutting flute cover the withdrawal column within the blank. The repeated probe placed the witness at sweep parameter **0**, on the stock boundary at part **(61.153584, −2.121212, 26.0) mm**. That point is **5.069883 mm radially** from the cutter centre and **4.2 mm above the prior cut floor**. The same dexel snapshot's direct occupancy query says air at the boundary witness and the tool witness.

The reported depth is the reconstructed boundary's **radial intrusion**, rather than a measured column of stock standing above the floor. At the job's 0.1 mm stock tolerance, the native boundary lattice would have **99,499,158** samples, above its **64 million** budget. The witness coordinates match the factor-three outer-contour lattice (about **0.423–0.424 mm** in XY). That points to budgeted boundary reconstruction as the source of the refusal. The diagnostic did not change the audit or convert this disagreement into a clearance certificate. [Boundary witness and nominal-envelope comparison](/private/tmp/s5-run56/witness.json) · [Diagnostic trace](/private/tmp/s5-run56/trace.log)

| Time through refusal | Seconds |
|---|---:|
| Wavefront planning | 12.197 |
| Spike link certification | 13.613 |
| Chronological audit | 10.291 |
| Native planning call including the above | 37.028 |
| Native posting | Unreached |

The native CLI exited 1 in 37.74 s. [Audit receipt](/private/tmp/s5-run56/live/prepared-audit.json) · [Operation outcome](/private/tmp/s5-run56/live/outcome.json) · [Supplied stream](/private/tmp/s5-run56/live/prepared-stream.json)

## Spike integration

`native.rs::LivePattern` and `native/prepared.rs` preserve the planner's individual in-level travel legs and feed modes. At level boundaries the spike certifies the two axial columns against its scheduled stock and uses its existing clearance height above the blank for the traverse. It then submits those legs with their own source IDs. `native/poses.rs::Mapping` supplies pass provenance for all in-level source chords.

The `prepared-native` feature is explicit. The default spike continues to build against its own workspace crates. The feature-gated run used a temporary manifest override to build against this production worktree. The intentional manifest/lock changes register the optional feature dependencies. The five changed spike files are `Cargo.toml`, `Cargo.lock`, `src/native.rs`, `src/native/poses.rs`, and the new `src/native/prepared.rs`. The manifest and lock were restored byte for byte to their portable paths after pointing. [Local opt-in dependency diff](/private/tmp/s5-run56/native-optin.diff)
