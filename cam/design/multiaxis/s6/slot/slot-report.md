# S6 polygon-flow app slot

The four-commit series starts at `c34fc093` and ends at `83ea8236b20d7a606d43c885601eee708a27f915` on local branch `s6-slot`. The patch applied in order to a temporary index at the base and reproduced the candidate tree. The branch is ready for the integration lane. It was kept local.

| Commit | Change |
| --- | --- |
| `1eb17060` | Applied the Mac prepared-connector and exact-audit commit. |
| `cca432d5` | Applied the Mac strategy registry, preview-only export policy and API test. |
| `5055bb56` | Trimmed the adapter to the live level contract, stock and link certificates, prepared connectors and audit hookup. |
| `83ea8236` | Registered polygon flow and exposed the operation-specific export blocker in the server readiness response. |

The **Strategy** field offers **Adaptive (new, experimental)** on 3D roughing. With `prepared-native`, the workbench can plan and simulate the checked path. The export readiness blocker is operation-specific, and the post endpoint returns HTTP 422. The default build shows the same choice and reports planner unavailability if selected.

## Adapter size

Counts cover tracked files and physical lines, including the manifest, under `cam/spikes/s5-front`.

| State | Files | Lines |
| --- | ---: | ---: |
| Imported S5 adapter | 94 | 43,010 |
| Adapter after trim | 21 | 4,542 |
| Adapter with polygon flow | 22 | 5,582 |

The trim removes Wavefront and tracker planning, bites, old front solvers and fallback cutters, the evaluator, diagnostic receipts and the legacy pose-block conversion. The adapter retains live section scheduling, chronological cutter columns, the stock and centre-domain link checks, motion-time transfer selection, certified arrival recovery, and the prepared interlevel and terminal connectors. The core audit still runs before path publication. Refused arrivals abort the operation.

The 1,038-line polygon-flow module carries over the geometry and parameters from `770b5bda`, using the existing `clipper2-rust = 1.2.0` pin. It drops the standalone plotting and measurement outputs and supplies ordered chart points with pass and lead ranges. The shared linker reads the incoming columns and preserves the submitted cutting chords. The app admits only constant-feed `SteadyEngagement`. Live app sections are sampled from the native stock view. The archived standalone candidate used sections from the production section dump, so its published Bracket chord count differs.

## NixOS checks

The checks used `nix develop ~/src/github.com/gardnervickers/chipwise -c`, `nice -n 15`, four Cargo jobs and Rust test threads, one Rayon thread and a 1,200-second API wait. The first attempts exposed a readiness response omission and adapter compile errors. Both were corrected in the series.

| Check | Result |
| --- | --- |
| `python scripts/check_crate_layers.py` | PASS, exit 0 |
| API test, default | PASS, 1 test in 34.17 s. Planner unavailability was visible and posting returned HTTP 422. |
| API test, `prepared-native` | PASS, 1 test in 85.34 s. The experimental revision took 30.278 s to plan, including the prepared audit, and 1.527 s to verify. |
| Default `cargo check --locked --profile ci -j 4 -p chipwise-cam-server` | PASS, exit 0 in 53.76s |
| Run 49 production camcheck on the app path | PASS, 1 test in 35.33 s |

The feature-on API run published **7 levels, 205 passes and 13,298 canonical moves**, including **12,903 cutting chords** at a constant **4,999.995 mm/min**. Verification reached 100% with **0 problems** at **0.1 mm** deviation tolerance. The same test confirmed the preview-only post refusal.

The production pin independently reposted the captured app geometry under its frozen Bracket fixture. It covered **12,903 of 12,903** cutting chords across all seven levels. Posted wrong-direction cutting, engaged fed links, rapid stock collisions, entry violations, omitted cut chords and omitted entry chords were all zero. Maximum posted cut endpoint error was **0.000071 mm**. The replay included **18** certified interlevel chords. Exact-stop cutting took **591.455 s** and non-cutting took **98.138 s**, against the pin's kernel non-cutting baseline of **622.367 s**.

The capture used a temporary test workspace and normal checked plan caching to read the canonical path. The diagnostic changes were confined to the API test harness and were removed before formatting the patch. The final trim also uses its existing path type alias in the adapter fields, with the same underlying type. The pin consumes its own after-path receipt format and applies its normal feed and retract conventions. This validation covers Bracket in the app and in the production pin. The full suite and byte-parity sweeps were outside the requested check.

- [Default API log](/tmp/s6slot-check/default-test.log)
- [Default build log](/tmp/s6slot-check/default-build.log)
- [Feature-on API log](/tmp/s6slot-feature-test.log)
- [Bracket API verification](/tmp/s6slot-check/app/bracket-verification.json)
- [Canonical-path receipt converter](/tmp/s6slot-check/app_to_pin.py)
- [Pin receipt](/tmp/s6slot-check/pin-result.json)
- [Pin log](/tmp/s6slot-check/pin.log)

## Apply and land

From an integration checkout on the intended base, apply the mail series.

```sh
robo-git am ~/src/github.com/gardnervickers/chipwise-wt/s5-logs/s6slot-out/adaptive-flow-slot.patch
```

On the landing candidate, the designated reviewer should run the project suite once per the integration rules and rerun the feature-on API test. These commands also reproduce the targeted checks in both configurations.

```sh
export CARGO_BUILD_JOBS=4 RUST_TEST_THREADS=4 RAYON_NUM_THREADS=1 CHIPWISE_CAM_TEST_WAIT_SECS=1200
project=~/src/github.com/gardnervickers/chipwise
nix develop "$project" -c nice -n 15 python scripts/check_crate_layers.py
nix develop "$project" -c nice -n 15 cargo test --locked --profile ci -j 4 \
  -p chipwise-cam-server --test api adaptive_experimental::experimental_adaptive_is_preview_only
nix develop "$project" -c nice -n 15 cargo test --locked --profile ci -j 4 \
  -p chipwise-cam-server --test api --features prepared-native \
  adaptive_experimental::experimental_adaptive_is_preview_only
nix develop "$project" -c nice -n 15 cargo check --locked --profile ci -j 4 -p chipwise-cam-server
nix develop "$project" -c nice -n 15 scripts/check.sh
```

Repeat the pinned camcheck with freshly captured Bracket receipts if landing changes the planner or its inputs. The pin is the Run 49 verifier backed by the `4605c8c2` production harness. Its executable SHA-256 is `cb34867ee12bf40e8197800724b5e612f5d2e4d255aeed5a3cd80c89383fed60`. To rerun it against this check's captured path on the NixOS box, use the same environment as above.

```sh
nix develop "$project" -c env S5_SAMPLE=bracket \
  S5_AFTER_DIR=/tmp/s6slot-check/pin-input \
  S5_AFTER_CAMCHECK=/tmp/s6slot-check/pin-rerun.json \
  nice -n 15 /tmp/s5-run49v/receipts/production/release/deps/chipwise_cam \
  s5_after_camcheck --ignored --nocapture --test-threads=1
```

To try the workbench from the candidate checkout, run the feature-enabled server. Open Bracket, leave the roughing operation enabled and disable the other cuts to match the whole-blank check, then select **Adaptive (new, experimental)**.

```sh
nix develop "$project" -c nice -n 15 cargo run --locked --profile ci -j 4 \
  -p chipwise-cam-server --features prepared-native --bin chipwise-cam -- serve --open
```

## Lane fix

Rebased onto `e211e943551f3d1d8761c3cfdf8f5fb68271cc89`. Regenerated both fixtures with `UPDATE_GOLDEN=1` and routed the three cutter-contact norms through `chipwise_trig::hypot`.

- `dd1ecc25702587bd6a982f0eaf8baff9fa444412` Prepared connectors for experimental wavefront roughing, audited after assembly
- `1119f44be1495206854114febbb0ddd78f51a648` Add experimental adaptive option behind a planner registry
- `2ab570cde3ef8f3f6f34e3e55a0050bdfab9d92a` Trim the experimental adapter to prepared motion certification
- `69d88e096daf2aedf0d5ae733b3593eeeacf9f18` Register polygon flow for experimental adaptive preview
- `e8043a25179e8ae8ca019dd98fc903f6b6fb66ca` Refresh operation fixtures and use deterministic cutter contact math

| Check | Result |
| --- | --- |
| `libraries::operation_kind_schemas_match_the_golden` | PASS |
| `libraries::operation_kinds_match_the_workbench_fixture` | PASS |
| `standard_transcendental_calls_only_shrink` | PASS |
| `cargo check` for the touched crates with `prepared-native` | PASS |

`git am` applied all five commits in a scratch worktree at the listed base. The applied tree matched `s6-slot`. Git reported whitespace warnings in the first inherited commit.

## Lane fix 2

Rebased onto `69ccbd04cbacbae355cf3dc649da96cd32d6fa00` without conflicts. All five original patches matched in `git range-diff`.

- `ff84a7c1ac5920d34292c6bc4d5c662b0cd14f0e` Prepared connectors for experimental wavefront roughing, audited after assembly
- `06456ff7f0e5d60f78379acace6a7d80e95f77a9` Add experimental adaptive option behind a planner registry
- `8157654d964edfacbb307be0c5611413d0b0a26a` Trim the experimental adapter to prepared motion certification
- `c977a15f33068b0394a000d883a15eed4f8edc1d` Register polygon flow for experimental adaptive preview
- `49fd8842d352bc3c671b607626b5343a2cf639ed` Refresh operation fixtures and use deterministic cutter contact math
- `3428a9d0108e8a19a7ecc36542d59a716f0de4a9` Refresh rough3d inspector golden for strategy selector

Regenerated `cam/web-next/tests/fixtures/inspector-golden.json` with `UPDATE_GOLDEN=1`. Only the `rough3d` and `rough3d / chip clearance` cases changed. Both now show **Strategy** at control 3 with **Adaptive**, **Adaptive (new, experimental)**, and **Pocket**. **Radial engagement** follows it, and **Stepover** moved to **More parameters / Strategy**. The fixture diff is 70 insertions and 18 deletions.

| Check | Result |
| --- | --- |
| Standalone inspector golden test with fixture updates disabled | PASS, 1 test |
| Full web-next Node suite via `npm --prefix cam/web-next test` | PASS, 126 tests |
| `cargo check --locked --profile ci -j 4` for the six slot crates with `chipwise-cam-server/prepared-native` | PASS |
| Exported patch applied with `git am` to a detached worktree at the base above | PASS, six commits and an identical Git tree |

Git reported 23 inherited whitespace warnings in the first patch. The scratch worktree was removed after verification.

On NixOS, `scripts/check_crate_layers.py` also passes with the new `chipwise-trig` dependency of `chipwise-sim`.
