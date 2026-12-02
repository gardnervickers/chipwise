# CAM acceptance metrics

## Worker checks

Run `nix develop -c scripts/check.sh --fast` from the repository root. It
uses the merge base with `origin/main` and includes staged, unstaged and
untracked files. Use `--since REF` to choose the comparison ref, `--all` to
select every check or `--dry-run` to inspect the plan. The planner always
checks crate layers. `cargo fmt --check` runs on changed crates but fails only
for changed `.rs` files, since several crates on main are not yet formatted. Cargo metadata selects affected crates and their workspace
reverse dependents for tests. Rust tests and the camcheck CLI build with the
`ci` profile in the workspace `Cargo.toml`: release optimization without LTO
and with 16 codegen units, shared with the full suite. The Nix shell and
`scripts/check.sh` default `CARGO_BUILD_JOBS` and `RUST_TEST_THREADS` to 8 so
concurrent lanes share a host. Set either variable to override it.

Measured on the arm64 Mac for WP-08.

| Check | Wall time |
| --- | ---: |
| Fast, camcheck CLI change with warm dependencies | 28.65 s |
| Fast, docs-only change | 0.29 s |
| Full source suite | 37m 14.38s |

The camcheck measurement includes rebuilding the changed CLI and used seven
Cargo jobs. The full measurement includes 29m 21s for the Rust workspace
test build and used four Cargo jobs.

Those Mac numbers predate the `ci` profile. The workspace has about 100 test
binaries, and with `lto = "thin"` and `codegen-units = 1` each one paid for
a whole-program link. On a 4-core Linux cloud machine, a cold workspace test
build took 2,511 s with the release profile and 571 s with `ci`. Running the
tests took 965 s and 943 s, all passing. About 900 s of that is the
`chipwise-cam` and `chipwise-cam-server` integration tests (`api` alone is
327 s). The new library crates take about 60 s together. The camcheck fast
and full baselines match under both profiles.

## STEP roughing sample MRR

Intermediate shelf cuts leave the programmed axial skin on floors that the
bulk stepdown previously missed. These cuts add machining time at less than
the full axial engagement. The sample MRR gates still count the entire posted
roughing cycle, including those cuts.

| Sample | Previous cutting / cycle MRR gates | Measured with shelf cuts | Revised gates |
| --- | ---: | ---: | ---: |
| Bracket | 4,400 / 2,300 | 3,872 / 2,073 | 3,650 / 1,900 |
| Manifold | 2,850 / 1,900 | 2,625 / 1,698 | 2,500 / 1,620 |
| Mold | 4,000 / 2,200 | 3,676 / 2,172 | 3,400 / 2,050 |

MRR is in mm³/min. The sample checks also measure shelf stock after posted
replay against the programmed bottom allowance plus job tolerance.

## Baseline review

Run the full source suite once per frozen candidate. Then run the full camcheck
tier and compare its evidence with the tracked baseline.

```sh
nix develop -c scripts/check.sh
nix develop -c python scripts/acceptance.py run --tier full
nix develop -c python scripts/acceptance.py diff --tier full
```

The full source suite includes the fast camcheck tier. The full camcheck tier
uses the finer pitch and rigid-replay cases. It is the baseline authority.
Use `--tier fast` for the coarse coupon checks. Both tiers support repeated
`--case ID` and `--out DIR`. Use the same output directory for run and diff.
The default is `.cache/cam-acceptance/<tier>/`. Read `diff.md` for the old and
new values, deltas, allowed bands, verdicts and structural changes.
`diff.json` contains the same evidence in machine-readable form.

The tracked reports are camcheck's baseline JSON with each `regions` list
emptied and its count, gouge count, largest depth and total volume kept in a
sibling `region_summary`. The files still decode as camcheck reports, which
the Lab reads for its "change since baseline" column. The
unreduced report sits beside each tracked one in the run directory as
`<case>.<tier>.json.raw` for diagnosis. The tracked reports use camcheck's
1e-6 quantization. The oracle evaluates gates
before rounding. [Bands](bands.json) apply to the diff. For symmetric bands,
use the largest of the absolute allowance, the relative allowance times the old
value's magnitude, and the spacing allowance times the old case pitch. Distance
bands use pitch. Volume, modeled time and angle bands scale with the old value.
Other floats get a small absolute allowance. Counts, indices, case spacing and
decisions are exact. The performance counters `point_count`,
`sweep_move_count` and serialized report bytes instead fail when they increase
to at least twice the baseline. A new nonzero counter from zero also fails.
Update [bands.json](bands.json) with a case ID and a JSON pointer to override a
single field. Include the reason and keep the default for other fields.
Set `tier` on an override that applies to just one tier. For the sphere-cap full
coupon, the Mac and Linux classified one fine-pitch cell on opposite sides of
the plate-edge and side boundary. They also chose diametrically opposite XY
witnesses for the same maximum on the cylindrical side. The overrides cover
the two scoped volumes and the two diagnostic coordinates.

Wall-clock time and peak process RSS are in the untracked `timings.json`
sidecar. Scheduling, system load and memory pressure vary across machines.
Timings are advisory by default. Save a prior sidecar from the same machine
and tier, then pass `--perf-reference FILE` to `diff` to fail on 2× growth.
Use the same cases and thread settings for performance comparisons.

Use `update --tier TIER` with the same run directory to print the diff and
write new baselines from a passing run. Limit the update with repeated
`--case ID`. Explain each moved number in the commit message, including the
case, metric, magnitude, reason and whether it crossed the band. Include the
gate or mutation evidence if an outcome changed. Register each new case ID
and its strategy key in [strategies.json](strategies.json). Track both tiers at
`<strategy>/<case-id>.<tier>.json`.

The blade's [fast L4 motion baseline][blade-motion] records achievable and
nominal time, their ratio, per-joint winding and decoder warnings for each
profile and dialect. The camcheck `blade_posted_cycle_and_winding` test
compares this evidence using the time, degree, fraction and count bands.

[blade-motion]: reference/coupon/turbine-blade/ball4.motion.fast.baseline.json

The [circle-segment evidence](barrel/README.md) includes the prepared blade
comparison on both machine profiles and both TCP dialects.

The barrel coupon baseline compares the curvature-derived pass spacing with
an exact Ball4 cross section at the same 0.040 mm crest. It tracks the largest reconstructed crest, maximum
gouge, planner point count and replay move count at 0.020 mm stock pitch.
The fine pitch is also used in the registered coupon reports so both tiers
resolve the gouge and inter-pass ridge mutations. [Fast coupon baseline](barrel/coupons.fast.baseline.json)

The prepared barrel blade is available for explicit Camcheck replay and in
the Lab. Its Fast L3 metrics include the common stock preparation and the
finishing operation. [Canonical blade baseline](barrel/turbine-blade.l3.fast.baseline.json)

The [swarf strategy baseline](swarf/strategy.fast.baseline.json) records the
generated passes alongside the authored coupon reports. The gate measures
predicted deviation on the sampled flute envelope and simulates posted motion
against the incoming blank at 0.10 mm pitch for the developable coupons and
0.22 mm for the blade. S4 compares the initial and refined poses before
linking. Both blade faces use the original 0.10 mm finishing tolerance. The
pressure pass clears the root by 0.6 mm and the suction pass by 8 mm to
certify cutting chords on the long flute. The replay starts from the full
rectangular blank and includes excess material outside the cutter sweep.

```sh
nix develop -c cargo test --locked --profile ci -p chipwise-gate --test plan swarf -- --nocapture
nix develop -c env CHIPWISE_ENFORCE_PLAN_BUDGET=1 cargo test --locked --profile ci -p chipwise-gate --test plan swarf -- --nocapture --test-threads=1
```

The [accessibility baseline](access/strategy.fast.baseline.json) records
dense point-query cross-checks on the pocket, blade and pinned mold mesh.
Every measured clear direction passes the point query, and every blocked
cell carries a verified witness. The mold's open tessellation and shifted
contact mask leave the sampled cones unresolved apart from their exact
direction certificates and the witnessed collisions at the flank. The
recessed-floor case compares canonical
and posted motion on table-table and head-head profiles through ISO TCP and
LinuxCNC TCP. The paired holder-omission test uses the original assembly in
posted replay to check that the fixture collision is detected.

The [fixed-index coverage baseline](access/auto-index.fast.baseline.json)
records the sampled area and ranked indexes for five pocketed faces across
the bundled generic profiles. These reports are checked in their Rust tests.

```sh
nix develop ~/src/github.com/gardnervickers/chipwise -c cargo test --locked --profile ci -p chipwise-gate --test plan access -- --nocapture
nix develop ~/src/github.com/gardnervickers/chipwise -c cargo test --locked --profile ci -p chipwise-ops-rotary auto_index -- --nocapture
```

The [adaptive roughing](adaptive/) and [pocket](pocket/) reports come from
ignored STEP and annulus posted replay tests. The plan budget uses the
fastest of three cold planner runs with a dedicated four-worker Rayon pool.
The reports record every sample and the median in seconds. Each trial starts
with fresh planner state, and the test compares canonical output across all
trials before replaying the fastest plan. The STEP timing starts after STEP
analysis, and the annulus timing starts after fixture construction.

## Try-out server

```sh
nix develop -c python scripts/tryout-refresh.py
```

The default clean checkout is `~/.claude/worktrees/chipwise-try`. The script
fetches `origin/main`, builds before replacing the listener, and waits for
`http://127.0.0.1:8792/`. It prints the commit, server log and 2× screenshots
of the workbench and the Lab when present. Use `--checkout`, `--ref`,
`--port`, `--host` and `--screenshot-dir` to override the defaults. Port
`8792` defaults to `~/chipwise-jobs`. Other ports use
`.cache/chipwise-tryout/<port>/jobs` in the chosen checkout. Pass
`--workspace` to use a different job directory. Playwright uses
`CHROMIUM_PATH`, Google Chrome on macOS when installed, or Playwright Chromium.
