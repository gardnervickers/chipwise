# CAM library conventions

## Crates and dependencies

| Tier | Rank | Crates and responsibilities (all prefixed `chipwise-`) |
|---|---:|---|
| Foundation | 10 | `tools` for tool definitions, `feeds` for feeds and speeds, `gcode` for G-code |
| Library | 20–95 | In rank order, `geom` for geometry and tolerances, `cutter` for tool profiles, `toolpath` for canonical part-frame motion, `kinematics` for machine models and lowering, `sim` for motion and stock simulation, `contact` for contact and clearance, `stockview` for planning stock queries, `camcore` for the operation framework, and `post` for output |
| Strategy | 100 | `ops-prismatic`, `ops-surface`, `ops-rotary`, and `ops-multiaxis` |
| Harness | 110 | `camcheck` for oracle coupons, metrics, thresholds, and mutations |
| App | 200 | `cam`, `cam-server`, `report`, `part-insight`, and `gcode-cli` |

Dependencies point to lower ranks. Foundation and app crates may depend on
peers. Strategies use `chipwise-camcore` for shared planning and never depend
on one another, including in tests. The one upward edge allowed is a strategy's
dev-dependency on `chipwise-camcheck`. The harness cannot depend on strategy or
app crates. For WP-04, inject the fixed-body clearance query into kinematics
through a trait or callback supplied by the caller so the reposition sweep in
plan §5.4 can use contact without adding a kinematics-to-contact dependency.

Run `python3 scripts/check_crate_layers.py` from the checkout. The checker
covers normal, build, dev, and target-specific dependencies, including
renamed and inherited entries. Register new crates in `crates/layers.toml`.
pytest runs the checker against the workspace and synthetic manifests.

## Planning contracts

- Use millimetres, millimetres per minute, and seconds. Use radians for angles
  in library math and degrees for rotary machine joint values, following
  `chipwise-kinematics`. Use `f64` throughout planning, including geometry
  and intermediate values.
- Keep geometry, stock, and canonical toolpaths in a right-handed part frame.
  The tool axis is a unit vector from the tip toward the spindle. Machine
  coordinates enter during lowering.
- Produce identical bytes for the same inputs at any thread count. Keep
  `HashMap` and `HashSet` iteration out of outputs, using `BTreeMap` or sorted
  vectors. Parallel work must reduce in a fixed order.
- Library APIs must never panic on bad input. Return typed `PlanError`-style errors that carry
  the operation, stage, part-frame location, and a machinist-readable message.
  Surface reachability, travel, winding, and collision errors during planning.
- Use `chipwise_geom::tolerance`. Start with the finishing budget (0.010 mm)
  or roughing budget (0.05 mm), scale the budget as needed, and sample and fit
  within each stage's share. Record deviations in millimetres, including the
  linear effect of tool-axis interpolation. Record and merge take the maximum
  within each stage. Sum across stages and check against the budget.
- Treat axis count as machine data. Reserve axis-count names in types, modules,
  and functions for machine definitions. Public types in plan §5 freeze after
  Wave 0. Change a frozen type in a separate reviewed commit that updates every
  dependent crate.
- Keep an MIT attribution header on ported camlib code that names the upstream
  source file and commit. Keep the library free of C and C++ dependencies.
  Forbid `unsafe` unless the package brief explicitly allows it.

## Ownership

Use the exact path and file-pattern assignments in [plan §8][packages] and
[§8A.7][acceptance-packages]. The shared crates have these ownership seams.

| Packages | Paths |
|---|---|
| WP-01 / WP-02 / WP-03 | `crates/chipwise-geom` / `crates/chipwise-toolpath` / `crates/chipwise-cutter` respectively |
| WP-04 / WP-05 / WP-13 | `crates/chipwise-kinematics` (coordinate with the simulator thread) / `crates/chipwise-camcheck` / `crates/chipwise-stockview` respectively |
| WP-10 / WP-11 / WP-12 | `crates/chipwise-contact/src/` with `locate*` / `level*` / `clearance*` respectively |
| WP-14 / WP-15 / WP-17 | `crates/chipwise-camcore/src/` with `{chart,pattern,axis,pipeline}*` / `link*` / `feeds*` respectively |
| WP-16 | `crates/chipwise-post`, with coordination on `crates/chipwise-gcode` |
| WP-20–24 / WP-25–28 / WP-30–32 / WP-40–43 | The assigned files under `chipwise-ops-prismatic` / `chipwise-ops-surface` / `chipwise-ops-rotary` / `chipwise-ops-multiaxis` respectively |
| WP-06–08 / WP-50–54 | App, workbench, acceptance, and integration paths in the plan |

A strategy supplies its pattern and parameters. Report gaps in stock,
contact, linking, or post support to the owning package.

## Tests and landing

Follow D9 for every strategy. Use analytic coupons, simulator metrics with
thresholds, and mutations that fail at the expected locations. Put fixtures
under the owning crate's `tests/fixtures/`. Run fast tests by default. Mark
slow Rust tests `#[ignore]` and run them in the full oracle tier.

Branch from `origin/main` and push the working branch for review. The reviewer
checks the brief against the diff and runs the package tests, the full oracle
tier where applicable, and `nix develop -c scripts/check.sh` once on the frozen
candidate. Rebase on `origin/main` for landing and avoid force-pushes. For
workbench features, apply the Lab, real-job, metrics, and try-out requirements
in [plan §8A.6][landing].

[packages]: cam-library-plan.md#8-work-packages
[acceptance-packages]: cam-library-plan.md#8a7-packages-this-adds-or-changes
[landing]: cam-library-plan.md#8a6-definition-of-done-for-a-landing
