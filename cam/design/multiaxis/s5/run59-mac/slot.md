# S5 run 59 · Experimental adaptive app slot

Production worktree `claude/s5-adaptive-slot` starts at `52195727`. That is the prepared-connector and exact-audit change on top of main `c34fc093`. The S5 implementation is pinned to `3c1a318a` from the spike worktree. The production changes are uncommitted.

## App behaviour

The **Strategy** field on a 3D roughing operation offers **Adaptive (new, experimental)** as `adaptive_experimental`. The native roughing kind, existing adaptive default and Pocket selection use the existing strategy implementations. The option is visible in both builds. Selecting it in a build without the adapter gives an operation refusal with “Experimental adaptive planner not available in this build.”

The planner registry resolves the experimental setting before ordinary kind dispatch. A feature-on application registry starts with the built-in strategies and fills the experimental slot. The registered adapter builds the fixed-axis preview from live part, stock, tool and operation settings. It uses the existing S5 level wrapper, link certification and prepared connector builder. The prepared connector pipeline validates the resulting stream and runs the exact native audit before publication. The workbench uses its existing toolpath and simulation endpoints on the published canonical motion.

Enabling an experimental operation adds an operation-specific readiness blocker and makes the plan ineligible for export. The post API responds with **422** and the experimental reason before cached post lookup or output creation. Both direct native posting and CLI post enforce the same policy. The workbench can continue to inspect or simulate the checked geometry. The experimental blocker has no “Post anyway” disposition.

## Dependency direction and files

`chipwise-cam` owns the spec, registration contract and export policy. It has no dependency on the spike. `chipwise-cam-server` has an optional dependency on the headless `chipwise-s5-adapter` package, which depends on the existing CAM interfaces. Both layers use the Cargo feature name `prepared-native`. Default server builds skip the adapter compilation. The feature-on build fingerprint includes the adapter sources and feature state so both job and operation caches distinguish it from the default build.

The checked-in adapter contains the pinned S5 planning and certificate source under `cam/spikes/s5-front`. Keeping the source there makes the feature build reproducible from one checkout. The extraction leaves out the spike CLI, fixture drivers, post harness, and diagnostic test modules. The native preview adapter takes the level planner from the registry rather than constructing Wavefront inside a planning call. Spike environment experiments and diagnostic destinations are disabled in this app preset.

| Area | Files |
|---|---|
| Registered option and export policy | `crates/chipwise-cam/src/engine/spec/{adaptive,settings,client}.rs`, `engine/spec.rs`, `engine.rs`, `lib.rs` |
| Server registry, preview and post refusal | `crates/chipwise-cam-server/src/{sessions,api,output,lib}.rs` |
| Optional build and cache identity | `Cargo.toml`, `Cargo.lock`, `crates/layers.toml`, server `Cargo.toml`, `build.rs`, `src/{build_fingerprint,plan_cache}.rs` |
| Pinned headless adapter | `cam/spikes/s5-front/Cargo.toml`, `src/{lib,native,section,tolerance,eval}.rs`, `src/{native,eval,plan}/` |
| In-process Bracket test | `crates/chipwise-cam-server/tests/api.rs`, `tests/api/adaptive_experimental.rs` |

The diff is **113 files, +43,325/−17**. The S5 adapter accounts for **94 files and 43,010 added lines**. The application, tests and lockfile account for **19 files, +315/−17**.

## Flow planner handoff

Implement the contract exported by `chipwise_s5_adapter` using the same `Level`, `ClearedColumns` and `Planned` types.

```rust
impl chipwise_s5_adapter::LevelPlanner for PolygonFlow {
    fn plan(
        &self,
        level: &chipwise_s5_adapter::Level,
        incoming: &chipwise_s5_adapter::ClearedColumns,
    ) -> Result<chipwise_s5_adapter::Planned, String> {
        // Return the path and chord tags from the polygon-flow pass.
        self.plan_level(level, incoming)
    }
}

registry.register_experimental_adaptive(chipwise_s5_adapter::NativeAdapter::new(
    PolygonFlow::new(),
    chipwise_s5_adapter::Settings::default(),
));
```

The registration currently uses `Wavefront` in `sessions::application_registry`. Supply the flow planner at this registration with `chipwise-cam-server/prepared-native` enabled. The registry method accepts any native adapter implementing `NextPlanner`. A flow implementation with its own package must depend on the shared adapter contract types so it can use the existing wrapper and audit.

- `Level` is one depth in physical chart millimetres. Read its stock, removable and protected sections, legal centre domain, cutter radius, stepover and engagement aim. The adapter resolves climb direction, whole-blank fixed-axis roughing, flat-tool geometry, allowances, shop feeds, spindle speed and the incoming stock from the native operation. `incoming.model` supplies constant cut feed, entry feed and flute length.
- Inspect `&ClearedColumns` as the chronological stock at level entry. The public point, axial and fed-strip queries provide conservative reach and clearance tests. Return a refusal as `Err(String)`.
- Return `Planned::from_path(points, pass_tags, lead_tags)`. The first point is the arrival anchor. Each later point's move kind describes its incoming chord. Keep removing moves separate from links, retractions and rapids, and tag inclusive pass and lead chord ranges against that sequence. The adapter certifies level links, rejects omitted source motion, constructs audited interlevel and terminal connectors, transforms coordinates into the part frame once, and assigns unique `PreparedSource { level, pass, chord }` IDs with explicit travel or removal intent. The prepared stream must be continuous and the audit must clear. The adapter publishes no partial path after a refusal.
- `Settings::load_control` reserves `SteadyEngagement`, `Balanced` and `SteadyChipLoad`. Only the constant-feed `SteadyEngagement` preset is admitted. The workbench exposes no load-control field.

## Mac verification

All four commands exited **0**. The checks were serial with `nice -n 15`, `CARGO_BUILD_JOBS=4`, `RUST_TEST_THREADS=4` and `RAYON_NUM_THREADS=1`.

| Arguments after `nix develop -c cargo check --offline --profile ci -j 4 -p chipwise-cam -p chipwise-cam-server --locked` | Result |
|---|---|
| Default | Pass |
| `--features chipwise-cam-server/prepared-native` | Pass, including the adapter dependency |
| `--tests` | Pass, type checking only |
| `--tests --features chipwise-cam-server/prepared-native` | Pass, type checking only |

The fixture-literal grep found zero production sample-name literals. No test, Bracket plan, byte capture or server ran on the Mac. Bracket end-to-end behaviour and default byte identity remain for the NixOS box. [Mac check driver](/private/tmp/s5-run59/final-checks.sh) · [Fixture-literal grep](/private/tmp/s5-run59/fixture-literal-grep.txt)

## NixOS box commands

Run from the candidate checkout in its `nix develop` shell. The two API invocations exercise the same test in both builds. The feature-on test checks the manifest, plans the Bracket preview, reads its canonical toolpath display and verification, and asserts the experimental post refusal. The default test checks visible planner unavailability and the same refusal.

```bash
export CARGO_BUILD_JOBS=4 RUST_TEST_THREADS=4 RAYON_NUM_THREADS=1
export CHIPWISE_CAM_TEST_WAIT_SECS=1200
ci_test() { nice -n 15 cargo test --locked --profile ci -j 4 "$@"; }
nice -n 15 python scripts/check_crate_layers.py
ci_test -p chipwise-cam-server --test api adaptive_experimental::experimental_adaptive_is_preview_only
ci_test -p chipwise-cam-server --features prepared-native --test api adaptive_experimental::experimental_adaptive_is_preview_only
ci_test -p chipwise-cam --test operation_catalog --test operation_kind_literals
ci_test -p chipwise-cam --lib engine::roughing::
ci_test -p chipwise-camcore --test link_audit prepared_
ci_test -p chipwise-cam-server --lib spec_parity::server_kind_and_parameter_tables_match_the_golden
ci_test -p chipwise-cam-server --lib workbench::tests
ci_test -p chipwise-cam-server --lib plan_cache::tests
ci_test -p chipwise-cam-server --lib output::tests
ci_test -p chipwise-cam-server --test api post::cli_post_refuses_operations_without_a_strategy
```

### Default byte identity

Run this capture in the same NixOS shell. It follows the earlier sample harness, with isolated source snapshots and a temporary ignored test in each. It compares the plan JSON, canonical path JSON and NC for Adaptive and Pocket on all three samples.

```bash
repo="$PWD"
scratch="$(mktemp -d -t s5-slot-parity.XXXXXX)"
mkdir -p "$scratch/base" "$scratch/candidate" "$scratch/before" "$scratch/after"
git archive 52195727 | tar -xf - -C "$scratch/base"
# Includes the candidate's unstaged sources and checked-in samples, and skips local build trees.
git ls-files -z --cached --others --exclude-standard | sort -zu |
    tar -cf - --null -T - | tar -xf - -C "$scratch/candidate"
vendor="$(realpath "$repo/cam/vendor")"
for tree in base candidate; do
    test -e "$scratch/$tree/cam/vendor" || ln -s "$vendor" "$scratch/$tree/cam/vendor"
done
cat > "$scratch/capture.rs" <<'RS'
#[test]
#[ignore = "explicit adaptive slot golden capture"]
fn run59_default_bytes() {
    let out = PathBuf::from(std::env::var_os("RUN59_CAPTURE").unwrap());
    for (sample, step) in [
        ("bracket", include_bytes!("../../../../../cam/samples/bracket.step").as_slice()),
        ("manifold", include_bytes!("../../../../../cam/samples/manifold.step").as_slice()),
        ("mold", include_bytes!("../../../../../cam/samples/mold.step").as_slice()),
    ] {
        let part = analyse_step(step).unwrap();
        for strategy in ["adaptive", "pocket"] {
            let (mut job, id) = sample_job(sample, &part);
            job.operations.iter_mut().find(|op| op.id == id).unwrap()
                .overrides.insert("strategy".into(), json!(strategy));
            let planned = Planner::default().plan_preview(&part, job).unwrap();
            let path = NextRegistry::production().plan_operation(&planned, &id).unwrap();
            let operation = planned.job.operations.iter().find(|op| op.id == id).unwrap();
            let (_, posted) = post_sample(&part, &planned, operation, path).unwrap();
            let prefix = format!("{sample}-{strategy}");
            fs::write(out.join(format!("{prefix}.plan.json")), serde_json::to_vec(&planned).unwrap()).unwrap();
            fs::write(out.join(format!("{prefix}.canonical.json")), serde_json::to_vec(path).unwrap()).unwrap();
            fs::write(out.join(format!("{prefix}.nc")), &posted.program.text).unwrap();
        }
    }
}
RS
for pair in base:before candidate:after; do
    tree="${pair%:*}"
    out="${pair#*:}"
    cat "$scratch/capture.rs" >> "$scratch/$tree/crates/chipwise-cam/src/engine/roughing/tests.rs"
    RUN59_CAPTURE="$scratch/$out" ci_test --manifest-path "$scratch/$tree/Cargo.toml" \
        -p chipwise-cam --lib engine::roughing::tests::run59_default_bytes -- --ignored --exact --nocapture
    (cd "$scratch/$out" && sha256sum -- * | sort -k2) > "$scratch/$out.sha256"
done
test "$(wc -l < "$scratch/before.sha256")" -eq 18
cmp "$scratch/before.sha256" "$scratch/after.sha256"
```
