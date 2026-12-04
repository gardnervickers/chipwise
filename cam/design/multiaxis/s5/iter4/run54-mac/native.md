# S5 run 54 — committed cutting history and Bracket native gate

## Part A — prepared fed links

The prepared roughing fallback certifies the cutting band of an uncompensated, fixed-axis linear floor link from the accepted canonical spans already committed into rolling stock and resolved cutting chords preceding the link in its current block. The existing same-block footprint, exterior endpoint proof and ordinary stock sweep retain their roles. At zero stock margin, the fallback bounds the link’s continuous disk sweep by a capsule, clips it to the blank and certifies each remaining region against prior cut volumes. A prior swept capsule must cover the region’s corners to contribute its axial removal interval. Those intervals must cover the complete cutting column. The fallback leaves unsupported geometry or an inconclusive subdivision unproved. The existing non-cutting assembly and fixed-scene sweeps still have to pass.

The proof uses nominal flat-tool geometry and the actual planned cut depth. It recognizes exact retraces and permits exact separation at a blank face, including tangency. If the rounded gap equals the radius, it checks the subtraction residual before accepting tangency. The tests also refuse missing cuts, an earlier fed link used as removal evidence and a cut shallower than the requested floor.

The exterior proof stays. With the shortcut removed, the synthetic Run 53 tangent regression failed both directly and through the native linker. The conservative box cover cannot certify boxes that straddle an exactly reused endpoint disk. The existing proof reuses that closed disk by station identity and certifies the intervening strip. The actual Bracket tangent chord 1954 also fails the combined-history test directly and succeeds with the exterior shortcut. Chord 1955 exercises the complementary proof. Its region is already clear in pass 0’s history while the current block alone leaves 0.973–0.982 mm². Both Run 53 tangent and rolling landing regressions pass with the retained shortcut.

The first Bracket rerun using committed history alone got chord 1955 through its fed-link check. It then refused L0 chord 2225. Pass 0 plus earlier cuts in the current block still leaves 0.000062–0.002275 mm², and the complete history through pass 1 combined with current-block cuts leaves zero. When a prepared fed link is stock-blocked and there is an accepted uncommitted prefix, the linker now commits that prefix and retries the piece. It still checks the fixed scene and non-cutting assembly and credits no later or rejected cut.

### Production changes

- `link/prepared_history.rs` implements and tests the continuous capsule and axial coverage check.
- `link/check.rs::explicit_links_clear` invokes the proof only for opted-in prepared roughing.
- `link/mod.rs::StandardLinker::link_once` and `link/links.rs::State::piece` pass the committed prefix boundary. If a stock refusal occurs with an accepted but uncommitted prefix, they commit that batch before retrying. The proof only receives the committed slice and earlier resolved cuts within the checked block.
- `link/cleared_plane.rs` shares the exact separation predicate with the history proof. The original exterior endpoint check remains in place.

The production diff covers five files, with 418 added lines and 24 deleted lines, including 331 lines in the new proof module and its tests.

### Focused tests and byte identity

All builds and checks ran serially under `nice -n 15` and `caffeinate -i`, with `CARGO_BUILD_JOBS=4`, `RUST_TEST_THREADS=4` and `RAYON_NUM_THREADS=1`. Each Cargo command below used `nix develop -c cargo test --offline --locked --release -j 4` followed by the listed arguments.

| Arguments or command | Result |
|---|---|
| `-p chipwise-camcore --lib link::` | 39 passed, 0 failed |
| `-p chipwise-camcore --test link_entries --test link_clearance --test link_audit --test pipeline_review_link` | 39 passed, 0 failed, one timing test ignored |
| `-p chipwise-cam --lib engine::roughing::` | 14 passed, 0 failed, 8 ignored including the temporary parity capture |
| `-p chipwise-cam --lib engine::roughing::tests::run53_default_bytes -- --ignored --exact --nocapture` | 1 passed against base and candidate |
| `-p chipwise-gcode --test fixtures` | 2 passed, 0 failed |
| `-p chipwise-cam --test operation_catalog --test operation_kind_literals` | 3 passed, 0 failed |
| `nix develop -c python scripts/generate-rust-feeds-fixtures.py --check` | Exit 0, 311 cases matched |

**18/18 files were byte-identical** against the scratch archive of `4de3decc`. The files comprise plan JSON, canonical toolpath JSON and posted NC for adaptive and pocket on Bracket, Manifold and Mold. The fixture-literal grep matched nothing in the added production lines. The temporary capture helper was removed. The first registry run saw two extra strategy literals in that helper. After restoration, all three registry tests passed.

[Focused commands](/private/tmp/s5-run54/focused.sh) · [Base capture command](/private/tmp/s5-run54/base.sh) · [SHA-256 receipt](/private/tmp/s5-run54/parity.json) · [Literal grep](/private/tmp/s5-run54/literal-grep.txt)

## Part B — Bracket native gate

**FAIL at the new rolling-stock landing in L0 pass 4.** The combined history proof gets the native chain past both previously refused fed chords, including 1955 and 2225. Native then reports `NoAdmissibleEntry` on the settled stock at pass 4. This is an axial access failure on replayable rolling stock. The prior analytic-blank problem and the embedded floor-fed proof now pass. Production edits stopped at this refusal.

| Level | Native lifts handed off | Accepted into the prefix | Refused | Unreached |
|---|---:|---:|---:|---:|
| L0 | 26 | 3 | 1 | 22 |
| L1 | 28 | 0 | 0 | 28 |
| L2 | 26 | 0 | 0 | 26 |
| L3 | 9 | 0 | 0 | 9 |
| L4 | 9 | 0 | 0 | 9 |
| L5 | 7 | 0 | 0 | 7 |
| L6 | 0 | 0 | 0 | 0 |
| **Total** | **105** | **3** | **1** | **101** |

The table excludes the successful initial entry and the six inter-level transfers that were never reached. Native fails before the first cut of pass 4, source chord 2507. It returns the operation refusal without an exportable path.

### Third refusal — axial landing

The requested landing is chart **(9.439297, −4.317422, −4.2) mm**, corresponding to part **(−52.560703, −46.317422, 21.8) mm**. The preceding endpoint is **92.874464 mm** away, beyond the native **2 mm** direct route and **15 mm** local stay-down limits. The radius is **6 mm**, so the disc reaches **1.682578 mm** into the blank’s XY projection. The blank bounds alone cannot prove it clear.

`crates/chipwise-camcore/src/link/links.rs::State::connect` reaches `entry.rs::air` and requires `check.rs::station_air` at zero stock margin before attempting the full retract and axial arrival. On the stock independently replayed from accepted blocks 0–3, the stationary full-assembly stock check is **false**. The non-cutting assembly check is **true**. A separate descent probe from part Z **36.1 mm** to **21.8 mm** also fails the full stock check. Its shank/holder, fixed-scene and gouge checks are clear. Native never reaches that descent in the failing operation.

The history-aware cutter-cylinder query returns **Unresolved** down to the floor and **Clear** if the bottom is **0.0001 mm** above it. It bounds stock top at **4.2 mm** above the floor. A grid of 3,209 disc samples finds zero occupied sites at each of nine heights, from the floor through floor +4.1 mm. An independent continuous XY capsule replay bounds remaining area under the landing disk at 7.386191–7.437782 mm² after blocks 0–1 and 0–0 mm² after block 2 and after block 3. The bounds refer to the floor projection. The grid and projected replay diagnose the refusal and the axial gate still needs its own full-column proof. The scratch replay uses the accepted prepared floor blocks individually. Truncating the native operation at pass 3 would trigger a separate, artificial terminal retract check, so that shortened run is not used to infer a production retract refusal.

[Native refusal](/private/tmp/s5-run54/live/outcome.json) · [Rolling-stock landing probes](/private/tmp/s5-run54/third-certificate/diag.json) · [Continuous floor replay](/private/tmp/s5-run54/landing-continuous.json) · [Tangent shortcut cross-check](/private/tmp/s5-run54/tangent-certificate/diag.json)

**Production spec.** Add a prepared-only removal-free axial certificate shared by `entry::air` and `entry::axial_approach`, at the point where the local stock sweep is inconclusive. For a flat, fixed-axis cutter descending on one XY centre, prove that the full disc from target floor through the initial material top is covered by accepted canonical sweeps and the blank exterior. Prove the limit at the actual floor, including the disc boundary. The successful floor +0.0001 mm probe supplies no authority for the final 0.0001 mm. Use the committed rolling prefix and retain the shank/holder, fixed scene, fixture, clearance-transfer and rapid eligibility checks. Preserve refusal when the history leaves an axial interval or a positive overlap, or when certification is unresolved. Regress the Bracket pass-4 landing, an earlier-cut-removed case and a target lowered beneath its proven floor. The same axial certificate must prove both the stationary landing and the descent before the linker emits the connection.

### Posted gates

Native lowering, posting, coverage, pinned camcheck and strict decoded geometry were blocked by the whole-operation refusal. The same run’s seven spike after-paths were posted independently as a control.

| Gate | Native | Spike control |
|---|---|---|
| Pinned production camcheck | No complete native toolpath | **Exit 0**, SHA-256 `c99bad6e…6acc3` |
| Omitted cut chords | Unavailable | **0**, 37,562/37,562 posted |
| Omitted entry chords | Unavailable | **0** |
| Engaged fed links | Unavailable | **0** moves / **0 mm** |
| Wrong-direction cutting | Unavailable | **0 mm** |
| Rapid stock collisions | Unavailable | **0** |
| Entry violations | Unavailable | **0** |
| Strict decoded geometry, 0.0001 mm | No native NC | **80/80** selected fed legs, zero stock witnesses, zero centre/protection excursions beyond tolerance |

The control’s maximum centre excursion was **0.000045244 mm**, its maximum protected-radius deficit was **0.000021607 mm**, and the largest planned-to-decoded endpoint shift was **0.000068246 mm**. The timed trace matched all 12 fields against pinned camcheck. The control non-cutting time was **147.157 s**.

[Pinned control receipt](/private/tmp/s5-run54/live/after-camcheck.json) · [Strict decoded control](/private/tmp/s5-run54/control-strict/summary.json) · [Trace matching receipt](/private/tmp/s5-run54/control-trace/bracket/flag-on/trace-status.json)

### Timing and worktrees

The full Bracket operation took **26.063 s** through the native refusal, including **11.859 s** of wavefront planning and **13.020 s** of spike link certification. Whole CLI wall was **26.78 s**. Native cycle and posting time are unavailable.

The spike’s real Cargo manifest and lockfile were pointed at the production worktree locally, and the saved opt-in diff was applied. All three spike files were restored byte for byte. All production edits are on the native-link worktree, uncommitted. The spike worktree retains only this report from the run.

[Temporary Cargo pointing diff](/private/tmp/s5-run54/cargo-pointing.diff) · [Native command](/private/tmp/s5-run54/native.sh)
