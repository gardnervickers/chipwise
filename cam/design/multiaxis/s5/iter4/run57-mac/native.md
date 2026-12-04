# S5 run 57 — prepared audit on native dexel columns

## Part A — cutter contact

The production base is `c93d07d2`, the Run 56 prepared connector implementation on `a324601a`. The prepared travel audit now takes the cutter's flat cylindrical geometry, fixed Cartesian axis, part-frame endpoints, and the caller's posted tolerance. `PlanningStock::audit_flat_cutter` walks the projected bounds on all three native ray grids. The candidate count includes rays rejected by their live bounds or by exact ray/volume intersection. Along each candidate ray, the check intersects the swept cutter volume with the intervals still flagged as material. It neither builds a stock mesh nor asks a point sampler to decide cutter contact.

The caller's **0.0001 mm** posting tolerance erodes the cylinder's sides and caps. The existing cylinder roundoff bound brackets the interval decision. Intersection with the smaller volume certifies contact. Intersection only with the larger volume is unresolved and refuses the operation. Reported contact depth is a certified lower bound for the reported dexel point. Unsupported cutter geometry or axis also returns unresolved. The native dexel grid bounds the work, and a clear move has examined every candidate column. A definite contact can end the scan early.

The existing stock checks for shank and holder, the independent fixed-scene and part-gouge sweeps, and the cut replay continue to run. For travel, the simulator's provisional replay still checks the shank and holder. Its zero-margin cutter collision verdict is superseded by the column audit. The provisional travel snapshot is discarded, so travel never removes material from the state used by later moves.

The new tests cover a top-of-blank withdrawal from the exact terminal cut station and a live column narrower than the sampling pitch. All five Run 56 regressions run through the new production audit.

### Focused tests and byte identity

Runs were serial under `nice -n 15` and `caffeinate -i`, with `CARGO_BUILD_JOBS=4`, `RUST_TEST_THREADS=4`, and one Rayon thread. Cargo commands used `nix develop -c cargo test --offline --locked --release -j 4` with the arguments below.

| Arguments or command | Result |
|---|---:|
| `-p chipwise-camcore --lib link::` | 32 passed |
| `-p chipwise-camcore --test link_entries --test link_clearance --test link_audit --test pipeline_review_link` | 46 passed, 1 timing test ignored |
| `-p chipwise-camcore --test link_audit prepared_` | 7 passed |
| `-p chipwise-cam --lib engine::roughing::` | 13 passed, 8 ignored including the temporary capture helper |
| `-p chipwise-cam --lib engine::roughing::tests::run53_default_bytes -- --ignored --exact --nocapture` | 1 passed on each of base and candidate |
| `-p chipwise-gcode --test fixtures` | 2 passed |
| `-p chipwise-cam --test operation_catalog --test operation_kind_literals` | 3 passed |
| `nix develop -c python scripts/generate-rust-feeds-fixtures.py --check` | Exit 0, 311 cases matched |

Adaptive and pocket on Bracket, Manifold, and Mold produced **18 of 18 byte-identical artifacts** against `c93d07d2`, covering plan JSON, canonical toolpath JSON, and posted NC. The capture helper was restored. The production diff is **8 files, +421/−64** including the new cutter geometry module. Fixture-literal search found zero matches in added production lines. [Focused commands](/private/tmp/s5-run57/focused.sh) · [Base capture](/private/tmp/s5-run57/base.sh) · [SHA-256 receipt](/private/tmp/s5-run57/parity.json) · [Fixture-literal search](/private/tmp/s5-run57/literal-grep.txt)

## Part B — Bracket native audit and posting

**PASS.** The prepared audit cleared every Bracket move. L0 source chord 1771 is the withdrawal rejected by Run 56's reconstructed boundary. It now clears against the dexel state following the cut into the same centre. The production audit ran before lowering and posting. No real or unresolved contact was reported.

| Level | Moves audited | Clear | Contacts | Unresolved | Columns tested |
|---|---:|---:|---:|---:|---:|
| L0 | 9,643 | 9,643 | 0 | 0 | 759,528 |
| L1 | 9,470 | 9,470 | 0 | 0 | 2,059,560 |
| L2 | 8,920 | 8,920 | 0 | 0 | 2,226,379 |
| L3 | 3,032 | 3,032 | 0 | 0 | 2,174,287 |
| L4 | 3,018 | 3,018 | 0 | 0 | 2,703,736 |
| L5 | 3,198 | 3,198 | 0 | 0 | 2,901,857 |
| L6 | 1,363 | 1,363 | 0 | 0 | 32,495 |
| **Total** | **38,644** | **38,644** | **0** | **0** | **12,857,842** |

The native command exited **0**. Decoded native motion matched all **38,644 of 38,644** prepared moves with **0 omitted cuts and 0 omitted entries**. The native posted replay found zero validation errors, zero gouge, zero collisions, and zero rapids through stock. Its largest tip rounding error was **0.0000707104 mm**, with zero axis deviation. [Prepared audit](/private/tmp/s5-run57/live/prepared-audit.json) · [Native NC](/private/tmp/s5-run57/live/native.nc) · [Native coverage](/private/tmp/s5-run57/live/native-coverage.json) · [Native replay](/private/tmp/s5-run57/live/native-replay.json)

| Phase | Real seconds |
|---|---:|
| Analyse and construct job | 0.445 |
| Wavefront planning | 11.684 |
| Spike link certification | 12.993 |
| Prepared stock audit | 675.150 |
| Native planning call, including wavefront, links and audit | 700.766 |
| Native posting | 0.310 |
| Full native command | 705.70 |

Audit CPU was approximately **675 s**. The process CPU observation at receipt write bounds the audit phase at **674.66–675.15 s** under its single-active-core execution. The full process consumed **693.12 s user + 12.07 s system CPU**. A one-second stack sample during the audit placed the main thread in per-move dexel replay. The audit consumed **96.3%** of native planning wall time. Native decoded non-cutting cycle time was **179.744 s**, comprising **118.114 s fed links** and **61.630 s rapids**. [CPU estimate](/private/tmp/s5-run57/audit-cpu.json) · [Stack sample](/private/tmp/s5-run57/audit-stack.txt) · [Schedule timing](/private/tmp/s5-run57/live/schedule.json) · [Native outcome](/private/tmp/s5-run57/live/outcome.json)

### Pinned production camcheck and strict decoded geometry

The pinned production test `s5_after_camcheck --ignored --nocapture --test-threads=4` exited **0** on the native prepared schedule. The tests and their trace run produced the same metrics. Comparing the emitted programs found the same **38,644** raw decimal XYZ endpoints in the same order and the same rapid/feed mode for every move. The pinned replay format assigns the cut feed to **111** non-removing fed descents, so it used **4,999.995203 mm/min** for those legs. Native NC preserves their **714.141562 mm/min** entry feed. This changes non-cutting time in the pinned receipt to **146.928 s**. The native replay measures **179.744 s**, below the pinned kernel's **622.617 s**. [Pinned executable hash](/private/tmp/s5-run57/pinned.sha256) · [Pinned camcheck](/private/tmp/s5-run57/gates/pinned-camcheck.json) · [Replay comparison](/private/tmp/s5-run57/gates/replay-equivalence.json)

| Zero gate | Result |
|---|---:|
| Omitted cut chords | 0 |
| Omitted entry chords | 0 |
| Engaged fed links | 0 moves, 0 mm |
| Wrong-direction cutting | 0 mm |
| Rapid stock collisions | 0 |
| Entry violations | 0 |

The strict verifier read the actual native NC decimals and mapped all motion commands to the prepared source stream. It tested **640** horizontal fed travel chords at the cutting floor across the seven levels. There were **zero** stock witnesses, crediting only prior removal moves in decoded order. Exact domain and protected-distance predicates found 26 centre excursions and one below-radius clearance before applying the shared posting step. The largest centre excursion was **0.000045244 mm**. The largest protected-radius deficit was **0.000021607 mm**. Zero exceeded **0.0001 mm**. [Decoded source mapping](/private/tmp/s5-run57/gates/native-motion-map.json) · [Strict stock and geometry results](/private/tmp/s5-run57/gates/strict-results/summary.json) · [Verifier driver](/private/tmp/s5-run57/run-strict.py)

The spike compiled against its own crates with defaults. The native run used the existing `prepared-native` opt-in and a temporary dependency override. Both Cargo files were restored byte for byte. This report is the only spike change for Run 57. [Dependency override](/private/tmp/s5-run57/native-optin.diff) · [Run commands](/private/tmp/s5-run57/native.sh) · [Gate commands](/private/tmp/s5-run57/gate.sh)
