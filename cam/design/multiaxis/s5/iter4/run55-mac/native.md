# S5 run 55 — axial landing certificate and Bracket native gate

## Part A — prepared axial landing

The new certificate applies to a bare landing of a prepared pass with a fixed ±Z flat cutter. It clips the cutter disc to the original stock enclosure and proves the full column from the prepared floor plus one posting step to the enclosure top. It uses the same canonical cut sweeps and conservative continuous rectangle coverage as the Run 54 fed-link proof. Only the committed prefix is evidence. Each rectangle must be covered in XY and by a continuous union of removed Z intervals. Unsupported geometry and unresolved coverage still refuse. The shared cover uses at most 8,192 rectangles per query.

The native adapter supplies the existing `POSTED_TOLERANCE_MM` (0.0001 mm) through the optional `LinkOptions::prepared_floor_post_tolerance_mm`. The option defaults to absent, requires `prepared_roughing`, and has no extra numeric tolerance. It participates in the linker's existing serialized fingerprint when set. In `entry.rs`, `air` and `axial_approach` share `prepared_axial_clear`. The fallback keeps the stock sweep for the shank and holder and requires the existing fixed-scene and gouge check on the descent. Descent admitted by this band stays fed. It supplies no rapid-clearance credit.

The regression proves landings with cuts at the floor or within the band. It rejects missing cuts, a fed link used as evidence, stock above the band and a column with an uncovered upper interval. The production diff is four files, 226 additions and 25 deletions, in `crates/chipwise-camcore/src/link/` (`entry.rs`, `links.rs`, `options.rs`, and `prepared_history.rs`).

The first Bracket run exposed a proof limit at the Run 54 landing. At L0 pass 4, the new proof reached the correct committed prefix and the shank and holder passed. The rectangle cover could not enclose the rim of the shared disc. Pass 2 contains cuts whose endpoint is exactly the landing centre. The proof now recognizes that closed disc by coordinate identity and supplies only the Z interval actually swept. A separate regression rejects a shifted disc and an exact disc cut above the allowed floor band. This change removes the subdivision problem at the landing while preserving the positive-overlap check.

### Focused tests and byte identity

Runs were serial under `nice -n 15` and `caffeinate -i`. Cargo used four build jobs and four test threads. The planner ran with `RAYON_NUM_THREADS=1`. Cargo commands used `nix develop -c cargo test --offline --locked --release -j 4` followed by the arguments shown.

| Arguments or command | Result |
|---|---:|
| `-p chipwise-camcore --lib link::` | 41 passed, 0 failed |
| `-p chipwise-camcore --test link_entries --test link_clearance --test link_audit --test pipeline_review_link` | 39 passed, 0 failed, 1 timing test ignored |
| `-p chipwise-cam --lib engine::roughing::` | 14 passed, 0 failed, 8 ignored including the temporary capture helper |
| `-p chipwise-cam --lib engine::roughing::tests::run53_default_bytes -- --ignored --exact --nocapture` | 1 passed on base and candidate |
| `-p chipwise-gcode --test fixtures` | 2 passed, 0 failed |
| `-p chipwise-cam --test operation_catalog --test operation_kind_literals` | 3 passed, 0 failed |
| `nix develop -c python scripts/generate-rust-feeds-fixtures.py --check` | Exit 0, 311 cases matched |

All **18 artifacts matched base `6776a47a` byte for byte**. They are plan JSON, canonical toolpath JSON and posted NC for both adaptive and pocket on Bracket, Manifold and Mold. The fixture-literal grep matched zero added production lines. The capture helper was restored after the byte capture.

[Focused test commands](/private/tmp/s5-run55/focused.sh) · [Base capture](/private/tmp/s5-run55/base.sh) · [Candidate capture](/private/tmp/s5-run55/capture.sh) · [SHA-256 receipt](/private/tmp/s5-run55/parity.json) · [Literal grep](/private/tmp/s5-run55/literal-grep.txt)

## Part B — Bracket native gate

**FAIL. The axial landing and descent certify. The departure from the preceding pass fails.** Native reports `NoAdmissibleEntry` for L0 pass 4 because it has no complete connector. Source chord 2507 is the first cut in that unreached pass. The first connector segment it cannot certify is the vertical withdrawal at the end of pass 3.

| Level | Lifts handed off | Accepted into prefix | Refused | Unreached |
|---|---:|---:|---:|---:|
| L0 | 26 | 3 | 1 | 22 |
| L1 | 28 | 0 | 0 | 28 |
| L2 | 26 | 0 | 0 | 26 |
| L3 | 9 | 0 | 0 | 9 |
| L4 | 9 | 0 | 0 | 9 |
| L5 | 7 | 0 | 0 | 7 |
| L6 | 0 | 0 | 0 | 0 |
| **Total** | **105** | **3** | **1** | **101** |

The lift table excludes the successful initial entry and six unreached interlevel connections. The adapter had assembled seven levels of planner poses. The native refusal prevented a complete canonical program, so decoded coverage, pinned production camcheck, all six zero gates, and the 0.0001 mm strict posted check are unavailable for this native candidate. The native CLI exited 1.

### Fourth refusal — withdrawal after a fed link

- **Departure.** Part **(−59.099857, 46.326550, 21.8) mm**, chart **(2.900143, 88.326550, −4.2) mm**. Source chord 2503 ends there as a fed `Link`. The spike then has a fed axial withdrawal to chart Z **0.05 mm** (4.25 mm of lift), followed by a rapid lateral traverse and fed descent. The native adapter handed the lift off as a pass break.
- **Landing.** Part **(−52.560703, −46.317422, 21.8) mm**. With the full committed prefix, both the prepared floor certificate and non-cutting assembly sweep pass. The descent from part Z **36.1 mm** to **21.8 mm** also passes the fixed-scene and gouge check. The lateral traverse is approximately **92.874 mm**.
- **Withdrawal eligibility.** `link/links.rs::State::record_tail` sets `cut_here = false` when the last pose comes from a fed link. Consequently `link/check.rs::Checks::release` cannot use its fed withdrawal from a terminal cut. Its flat-tool, axial and above-flute predicates and the shank/holder stock check are all true, with stock top **4.2 mm above the tip** at zero stock margin and a **40 mm** flute. The full-body `stock_clear(motion, false, 0.0)` returns **false** and the independent fixed-scene and gouge check returns **true**, even after the predecessor commits (16 spans). The 6 mm cutter reaches 1.673450 mm into the original blank projection at that station. Both the 5.20000004 mm minimum lift and the four full-retract candidates refuse their initial withdrawal. Their part-frame Z targets are 27.00000004, 36.10000000, 264.37416998, 492.64833996, and 949.19667992 mm.
- **Independent floor replay.** A continuous XY capsule replay bounds the stock left under the departure disc at **0.532493–0.545338 mm²** through pass 2 and **0–0 mm²** through pass 3. The projected check locates the clearance created by pass 3. It does not certify the 3D withdrawal. [Departure replay](/private/tmp/s5-run55/departure-continuous.json)
- **Drop rule.** This is a withdrawal-class failure and remains after the Run 55 landing proof succeeds. Production changes ended at the landing fix. The additional traces were temporary diagnostics and were restored.

[Native refusal](/private/tmp/s5-run55/live/outcome.json) · [Saved-pose withdrawal trace](/private/tmp/s5-run55/trace.log) · [Run 54 landing comparison](/private/tmp/s5-run54/landing-continuous.json)

### Alternative design — prepared connectors, audited after assembly

Add one opt-in path that accepts the spike's ordered, already-certified connector motions as well as its cut poses. Preserve the planner's lift, traverse, descent and fed-link endpoints, feeds and source IDs. The linker assembles continuity and provenance and validates the canonical path. It makes no new route choices on that path. Carry connector intent explicitly so a fed axial arrival remains non-removing for the audit. Canonical `MoveKind::Plunge` is ordinarily a cutting kind, so its name alone cannot express that obligation.

| Location | Change |
|---|---|
| `cam/spikes/s5-front/src/native/poses.rs::append` and `native.rs::LivePattern::prepare` | Lower certified transfer records, including the three lift legs, alongside the existing poses. Pass the ordered prepared program through the opt-in native route. |
| `crates/chipwise-camcore/src/pattern.rs`, `pipeline/resolve.rs::resolve_with_options` and `pipeline/mod.rs::finish_plan` | Carry and validate the typed prepared connector stream. Keep tool, setup frame, cut order and source IDs bound to the same operation. Continue the existing pose and fixed-scene validation for cuts. |
| `crates/chipwise-camcore/src/link/mod.rs::StandardLinker::link_once` | Assemble the supplied prepared moves without calling `State::connect` for them. Validate continuity and ownership before returning any canonical path. |
| `crates/chipwise-camcore/tests/link/audit.rs::audit_with_margin` and `crates/chipwise-stockview/src/commit.rs::DexelStock::commit` | Reuse the existing audit algorithm in production code. Audit stock against the same incoming state and exact chronological predecessor. Use native scene clearance and gouge sweeps, then replay against independently updated stock. As the existing audit does for a fed link, use a shadow cut when a travel kind suppresses removal in the simulator. Refuse the whole plan on contact or an unresolved check. |
| `crates/chipwise-cam/src/engine.rs::OperationChain::with_input` and `crates/chipwise-gate/src/chain.rs::lower_and_post` | Supply one replayable incoming snapshot to the audit. Lower and post only after audit success, then require normal decoded coverage and posted replay gates. |

Rough size is 200–350 production lines to carry, assemble and audit the stream, plus 60–100 spike lines and focused positive and negative regressions. Audit the vertical legs and the traverse independently. Regress missing enabling cuts, a corrupted transfer leg, swept holder and fixture contact, loss of a source chord in posting, and atomic whole-operation refusal. A fed departure or landing at its own cut surface uses the named posting contract. Positive overlap outside that contract remains a failure.

This would retire the prepared-only Run 53 linker snapshot/rolling branch and the `contains_with_exterior_endpoints` proof, the Run 54 embedded fed-history proof and its early batch-commit retry, and the Run 55 axial column fallback, station-identity logic and linker option. Replayable stock initialization still has a purpose at the audit boundary. Existing linker modes and the ordinary posted validation remain in place. No alternative-design code was built.

### Timing and worktrees

The full Bracket planning call took **25.995 s** through refusal, including **11.792 s** wavefront planning and **13.011 s** spike link certification. The whole CLI took **26.70 s**. There is no native posting or cycle time.

The spike Cargo manifest and lockfile were temporarily pointed at the production worktree. The saved native opt-in diff was applied with one additional line supplying the existing posting step. Both Cargo files and `native.rs` were restored byte for byte. The only spike artifact from this run is this report. Production changes remain uncommitted.

[Temporary Cargo pointing diff](/private/tmp/s5-run55/cargo-pointing.diff) · [Temporary opt-in and tolerance wiring](/private/tmp/s5-run55/native-optin-and-tolerance.diff)
