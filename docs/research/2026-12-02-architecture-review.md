# Chipwise architecture review: generality across strategies and axes

Dec 2, 2026. Imported from the project's review doc. Line references are against main `82e353e`; verify against current code before acting.

## Verdict

The library is axis-general. The product is not yet, and the gap sits in one place: the app's per-operation adapters.

Below the app, 3, 4 and 5 axis share one model. There is one part-frame toolpath, one lowering path driven by machine data, one linker, one tri-dexel stock and one clearance scene. The gate proves that on five machine profiles. I found no fork by axis count in the toolpath, contact, stock or post crates.

Above the library, every production operation is pinned to a plane chart and a fixed tool axis by its own adapter in `chipwise-cam/src/engine/`. Wrapped contour, facing, trace and parallel already pass on a cylinder chart in library tests, and the lead/lean, accessible and curvature-matched axis policies pass in the gate. None of that can be reached from the workbench. Today the product is 3-axis, indexed 3+1 and 3+2, plus swarf.

Adding a strategy has the same shape of problem. A strategy is defined in two halves (pattern in an ops crate, adapter in the app), its parameters cross as untyped JSON, and about 290 string comparisons on the operation kind are spread over shared app files. The settings refactor removes the declarative part of that. It does not yet remove the behavioural part.

Nothing here needs a rewrite. The recommended changes are small and mostly mechanical. Reviewed at main `82e353e`, read-only.

## What is sound and should be kept

- **One canonical toolpath.** `Span` in `chipwise-toolpath/src/model.rs:33` covers constant-axis curves, simultaneous pose samples, cycles, repositions and events. Fixed-axis work keeps true arcs. Nothing in it names a machine or an axis count.
- **Machines are data.** Six bundled profiles (`chipwise-kinematics/profiles/`) go through one `lower`. Rotary travel, winding, solution choice and body collisions come from the profile.
- **Charts are one abstraction now.** `ChartGeometry` lives in `chipwise-geom/src/chart.rs:78`. Plane and cylinder are fast paths behind `standard()`, and an out-of-tree cone chart passes in `chipwise-gate-extension/tests/cone.rs` with no core edits.
- **Posts are a registry.** `tcp::Dialect` (`chipwise-post/src/tcp/dialect.rs:165`) carries a descriptor and an options schema. 3-axis output uses the same emitter.
- **Production has an independent verifier.** The server replays the posted program against stock and fixtures, and unaccepted errors block posting (`chipwise-cam-server/src/output/verification.rs:21`). Every planned path also passes `Toolpath::validate` (`chipwise-camcore/src/pipeline/mod.rs:226`).
- **Layering is enforced.** `crates/layers.toml` ranks every crate and strategy crates cannot depend on each other.
- **Planning is cacheable by construction.** Charts, patterns, policies and admissible sets all contribute to an operation fingerprint, and anything that does not opts out of caching.

## Findings

High means it blocks the plan's generality promise or keeps causing conflicts. Medium means fix before the related wave. Low means write it down.

### F1. Each app adapter chooses the chart and the tool axis, so axis generality stops at the app (High)

All eleven adapters build `PlaneChart::new(frame)` and `Fixed(axis)` themselves:

- `chipwise-cam/src/engine/facing.rs:29,123`, `contour.rs:42-43`, `roughing.rs:157-158`, `holes.rs:51,270`, `chamfer.rs:51,149`, `trace.rs:65,68`, `rest.rs:127,248`, `next_floor.rs:120,168`, `next_wall.rs:98,241`, `next_surface.rs:106-112`, `next_swarf.rs:77,153`.
- No non-test code outside camcore and stockview constructs a `CylinderChart`. `LeadLean`, `NormalToAxis`, `Accessible` and `CurvatureMatched` are used only by `chipwise-gate/tests/plan/*`.
- `chipwise-ops-rotary` holds indexing only (`auto_index`, `indexed`). Plan packages WP-31 (wrapped) and WP-32 (rotary finishing) have no home in the app. `chipwise-ops-multiaxis` holds swarf only.

**Why it matters.** Chart and axis policy are meant to be orthogonal to the strategy (plan section 5.9). Because each kind's adapter picks them, every new axis mode multiplies by the number of kinds: a wrapped contour or a parallel finish with lead and lean means a new kind or an edit in each adapter. On the A-axis rotary this is the difference between indexed-only and wrapped or continuous work.

**Fix.** Resolve orientation once, outside the adapters. Add an `OperationFrame` to `NextPlanInput` that carries `&dyn Chart`, `&dyn AxisPolicy` and the nominal axis, built by one function from the operation's orientation setting, the setup and the machine. Start with the two modes that exist (setup plane, indexed plane), so step one is a pure move of `environment::operation_frame` (`engine/environment.rs:99`) and the eleven constructions. Then add `Wrapped { rotary axis, radius }` and `Policy(LeadLean | NormalToAxis | ...)` as data. Strategies that cannot take a mode refuse through F2's capability check.

### F2. Shipping strategies are not held to the generality matrix the plan requires (High)

Plan section 8 says the first strategies are built generalized: the same code on a plane at any orientation, on the cylinder chart, and under an axis policy, each with a rotary coupon.

- Proven at library level: contour (`chipwise-ops-prismatic/tests/contour.rs:309`, wrapped across the seam on `xyza-table` and `xyzac-table-table`), facing (`tests/facing.rs:656`), trace, and parallel (`chipwise-ops-surface/tests/parallel.rs:13`).
- Plane only, by an early return on `StandardChart::Plane`: holes (`chipwise-ops-prismatic/src/holes.rs:296`), floor (`floor.rs:137`), wall (`wall.rs:173`), chamfer (`chamfer.rs:479`), contour's stock entry (`contour/stock.rs:130`), rest (`chipwise-ops-surface/src/rest.rs:91`).
- Adaptive has no cylinder test and no cylinder path that I could find, although the plan names rotary roughing by radial levels as a first target.
- The gate's own strategy tests (`chipwise-gate/tests/strategy/contour.rs`, `clearing.rs`) run toy patterns on a plane, not the production strategies.

**Why it matters.** Which strategy works on which chart, policy and machine is knowledge held in scattered `else` branches and test file names. Nobody can see the matrix, so nobody can see it shrink.

**Fix.** Let each strategy declare capabilities as data in its spec: charts (plane, cylinder, any), axis (fixed, policy), and required machine features. Add one table-driven gate test that runs every registered strategy on every cell it claims, on `xyz`, `xyza-table` and one 5-axis profile, and asserts a typed refusal on cells it does not claim. Gaps then show up as rows, and the UI can hide what a machine cannot do.

### F3. A strategy is defined in two halves joined by untyped JSON and kind strings (High)

- `NextPlanner` adapters live in the app crate. `chipwise-cam/src` is 35,000 lines against 21,700 for the four ops crates together.
- `NextPlanInput` passes geometry, setup and tools as `serde_json::Value` (`engine.rs:56-68`). Each adapter reads parameters by string key and re-validates them, for example `facing.rs:47-100` and `next_swarf.rs:60-130`. That is an eighth hand-kept list, and it is the one where a typo fails at run time.
- The shared chain branches on kind: `engine.rs:499-502` (`edge_chamfer`, `finish_selection::supports_kind`, `rest_kind`) and `engine.rs:568` (`rest_rough`).
- Kind comparisons outside tests: `job.rs` 58, `lib.rs` 42, `operation_targets.rs` 34, `presentation.rs` 31, `cutting.rs` 26, `plan.rs` 20, `operation_metadata.rs` 18, `engine.rs` 17, `draft.rs` 11, plus the report and plan-cache crates.
- `NextRegistry::production()` registers 25 names for about 14 planners (`engine.rs:256-280`). `spot`/`spot_drill`, `tap`/`tapping`, `thread`/`thread_mill` and `holes`/`drilling` are aliases kept by hand.
- Nine adapters splice spindle and coolant events into the path after the chain returns (`facing.rs:150`, `roughing.rs:239`, `holes.rs:446`, `contour.rs:353`, and five more).

**Fix.** See the settings section below. In short: the spec owns typed parameters, aliases, the chain mode and capabilities, and the registry holds one entry per strategy.

### F4. The planner cannot see machine travel or moving machine bodies (High for 4 and 5 axis)

- `PlanEnv::pose_obstacles` is reserved and rejected if supplied (`chipwise-camcore/src/pipeline/env.rs:65-69,82`, `resolve.rs:206`).
- `AdmissibleAxes` answers for a direction only (`chipwise-camcore/src/axis.rs:466`). Linear travel is not checked while planning.
- Machine bodies are swept only during lowering (`chipwise-kinematics/src/machine_clearance.rs`).

**Why it matters.** Plan principle 4 says to refuse at planning time, and the standing rule is that collision avoidance uses the machine model. Today the planner avoids the part, fixtures and stock. A chuck, tailstock, trunnion or head collision, or a linear over-travel after the table swings, appears as a lowering error once the operation is already planned. `TiltAway` and `Lift` cannot react to it.

**Fix.** Two steps. First, a travel check in resolve: solve inverse kinematics for each resolved sample through `MachineAdmissible::machine()` and raise a located planning error. Second, implement `PoseObstacles` on top of `MachineGeometry` so resolve and the link checks query machine bodies at a pose, and tilt or lift can respond.

### F5. Axis-count and part-Z special cases in generic code (Medium)

These are small individually. Together they mean the same operation behaves differently on a rotary machine or when indexed away from part Z.

| Where | What forks |
| --- | --- |
| `chipwise-kinematics/src/lib.rs:333` | A single table rotary named A uses its own `XyzA` solver. Every other layout, including a single B table, uses `RotaryChain`. The single-A machine runs the path the 5-axis profiles do not share. |
| `chipwise-kinematics/src/lower.rs:68,536` and `chipwise-cam/src/chain.rs:210` | `xyz_entry_clearance_z` is a lowering option valid only with no rotaries. |
| `chipwise-cam/src/chain.rs:153-166`, `chipwise-cam-server/src/program.rs:175` | `lower` and `lower_indexed` are separate entry points chosen by the server. |
| `chipwise-cam-server/src/program.rs:185-187` | Blend certification runs only when the machine has no rotaries. |
| `chipwise-camcore/src/link/in_piece.rs:55` | Machine-aware in-piece links only when the machine has no rotaries. |
| `chipwise-camcore/src/link/mod.rs:358` | The stock entry probe is used only if every sample axis equals part +Z. |
| `chipwise-camcore/src/link/check.rs:1570` | Cleared-plane reuse only for part +Z or -Z. |
| `chipwise-cam/src/chain.rs:91` | Finishing prefix chosen by `normal == Unit3::Z`. |
| `chipwise-sim/src/motion.rs:568` | `winding_turns` is reported for A only. Controller rotaries are named slots `rotary_a`, `rotary_b`, `rotary_c`. |

**Fix.** Express each test against the operation's chart frame or the machine's data, not part Z or rotary count. Retire `XyzA` into `RotaryChain` behind a differential test on `xyza-table`. To stop new cases, add a rotated-twin test: plan a coupon, plan the same coupon with part, stock, fixtures and setup rigidly rotated, and require the same toolpath up to that rotation. That test fails on every part-Z shortcut without anyone having to find it by reading.

### F6. The gate and the app do not run the same chain end to end (Medium)

- `chipwise-cam/src/chain.rs:1-6` says lowering and posting mirror the gate's chain and should move onto it later.
- Finishing kinds plan through `resolve_with_options` plus `link_resolved` (`chain.rs:83-109`) while the gate uses `plan_with_fixture_leftovers`.
- The production planning path depends on `chipwise-gate`, which `layers.toml` ranks as harness.

**Why it matters.** The gate certifies a sibling of what ships. A fix to one lowering wrapper can miss the other.

**Fix.** Move `chain` (plan, lower, post, decode) to a library-tier crate just below the strategies, with cancellation, dialect options and labels as inputs. The gate and the app both call it, and `chipwise-cam/src/chain.rs` shrinks to error mapping.

### F7. Invariants are enforced, but certification is implicit (Medium)

Gouge, holder and fixture clearance are checked inside resolve and the link checks, and the posted replay catches what slips through. Three things are not structural yet:

- **Skipped checks are chosen by flags.** `finish_plan` takes the `link_resolved` fast path when smoothing, arc fitting and avoid regions are off, on the comment that those curves were already checked (`chipwise-camcore/src/pipeline/mod.rs:207-215`). The resolved pass does not record which checks certified it.
- **Paths are edited after validation.** Nine adapters insert spans after the chain returns, `chipwise-ops-rotary/src/indexed.rs:203` inserts into a planned path, and `chipwise-ops-prismatic/src/holes.rs:535` appends milling spans. Most are events, but nothing forces a second validation.
- **Stock coverage is a finding, not a contract.** The gate holds an operation to named target faces. In the app, leftover is a warning from the replay with no per-operation target region declared by the strategy.

**Fix.** Carry a small certificate on `ResolvedPass` (gouge, assembly, fixtures, stock, each with the tolerance used) and have validation require one on every cutting move, so a fast path is provable. Make spindle and coolant an `OpInput` field emitted by the chain, which deletes the nine splices, and hand adapters a `ValidatedToolpath` they cannot mutate. Let the strategy return its intended removal region with the path so the replay can judge coverage against intent.

### F8. Extension traits and the two core files are absorbing special cases as flags (Medium)

- `AxisPolicy` has 13 methods, including `accessible_options()` returning one policy's concrete options and `guide_keys()` for another (`chipwise-camcore/src/axis.rs:188-265`).
- `Pattern` has 8 (`pattern.rs:158-240`). `StockView` has 27, including `excludes_axial_cylinder`, `entry_probe_bounds` and `entry_support_height` (`chipwise-stockview/src/lib.rs`). `LinkOptions` has 28 public fields, including `finish_wall_stock` and `spline_stay_down` (`link/options.rs:208`).
- `pipeline/resolve.rs` is 3,242 lines with one `impl PassResolver` from line 1143 to 2916. `link/check.rs` is 1,884 lines. They are the second and fourth most-touched files since Nov 29.

**Why it matters.** Principle 7 says to fix the framework, not the strategy. That is happening, but each fix lands as another default method or boolean in the same few files, which is why those files need a single owner and still conflict.

**Fix.** Split `PassResolver` into stage types with narrow inputs and outputs (axis, locate, clearance, pieces), one file each. Group `LinkOptions` into `entry`, `leads`, `links` and `stock` sub-structs so two branches adding options touch different structs. Move policy-specific and stock-specific accelerators behind optional capability traits, so the base traits stop growing. Do this with the adaptive thread, in a quiet window.

### F9. Boundaries to write down (Low)

- At most two rotaries (`chipwise-kinematics/src/profile.rs:184`), and joints are six fixed slots X, Y, Z, A, B, C.
- A machine record without TCP codes is rejected, even plain `xyz` (`profile.rs:183`). The earlier review suggested moving the codes to the post dialect.
- `Span::Spline` is fixed-axis only, and the dialect capability is named `supports_xy_cubic_splines`.
- `MachineEvent::ToolChange` still carries the controller tool number and length register in the part-frame toolpath (`chipwise-toolpath/src/model.rs:386`).
- `continuous_rotaries` is still read from untyped `additional_fields` (`profile.rs:189`).

## What the per-strategy settings design should also cover

The [settings design](https://claude.ai/artifact/HvJtKnzRKJHTjYE3DCq7fw) is right and its five steps should go ahead as written. It removes the declarative duplication: catalog, validation, units, UI fields. These are the gaps I would fold into it, in order of value. None changes steps 1 to 5. They extend `StrategySpec` and promote part of step 6.

1. **The planner's own parse is the missing list.** The design derives the catalog, the server and the UI from the spec, but each adapter would still read `operation.params["stepdown_mm"]` by hand. Have the spec hand the planner typed values: either a `Params` struct per strategy that the spec deserializes and validates, or typed setting handles (`spec.get(op, &STEPDOWN)`) so an unknown key is a compile error. Without this, adding a setting still touches two places that can disagree.
2. **Put the chain mode in the spec.** The `if kind == ...` chain in `engine.rs:499-515` and the `rest_rough` case at `engine.rs:568` decide how a strategy is planned and linked. Add `chain: Standard | Finishing | Custom(fn)` to the spec in step 2, while the registry signature is changing anyway. That removes `engine.rs` from the hot list, which the design's six tables do not cover (33 touches since Nov 29).
3. **Aliases live only in the spec.** The registry should hold one entry per strategy and resolve `tap`, `spot`, `thread` and `holes` through `ui_kinds`. Today the same aliases exist in `engine.rs`, `draft.rs` `native_kind` and `operations.js`.
4. **Add capabilities.** Charts, axis modes and machine features the strategy supports (F2). The server ships them in `operationKinds` so the UI can hide or explain what the selected machine cannot do, and the matrix test reads them.
5. **Shared families should mirror shared engine structs.** Orientation and tool axis (F1), leads and links (`LinkOptions`), feeds (`MoveFeeds`), spindle and coolant are framework inputs, not strategy settings. Declare each once as a family that maps to its camcore struct, so a strategy opts in to a family and cannot re-declare a lead-in with a different unit.
6. **Promote the behavioural hooks from optional to planned.** Step 6 lists `job.rs` `CutContext` and `operation_metadata.rs`. The same treatment is needed for `operation_targets.rs` (34 kind branches), `cutting.rs` (26), `finish_selection::supports_kind`, `rest_kind`, the plan cache and report readiness. Otherwise a new strategy still edits five shared Rust files after the refactor. They can each be one small branch: add a hook to the spec, move one kind, repeat.
7. **Move the guard test earlier.** The test that fails when `operations.js` or `draft.rs` gains a literal key should land with step 5, not after it, or the tables grow back while follow-ups wait. Add the same guard for a kind-string literal outside a strategy module.

## Recommended sequence

Each row is one branch that is green on its own. Rows 1 and 2 add tests only, so they can run now beside the queue drain. Rows 3 to 6 touch `engine/*.rs` and should be serialized with the settings refactor's steps 2 and 3, which touch the same files. Rows 7 to 11 touch camcore and kinematics and belong to those owners.

| # | Change | Touches | Finding | Size |
| --- | --- | --- | --- | --- |
| 1 | Rotated-twin test for facing, then one strategy per branch. Record failures as known gaps, do not fix yet. | new test file in `chipwise-gate/tests` | F5 | S |
| 2 | Capability matrix test, with capabilities in a test-local table until specs exist. Asserts pass or typed refusal per (strategy, chart, machine). | new test file in `chipwise-gate/tests` | F2 | S |
| 3 | `OperationFrame` on `NextPlanInput`. Adapters stop building `PlaneChart` and `Fixed`. Pure move, no behaviour change. | `engine.rs`, `engine/*.rs` once each | F1 | S |
| 4 | Spindle and coolant as `OpInput` fields emitted by the chain. Delete the nine splices. Adapters receive a validated path. | camcore `env.rs`, `linker.rs`, `engine/*.rs` | F3, F7 | S |
| 5 | With settings step 2: typed parameters, aliases, chain mode and capabilities in `StrategySpec`. Delete the `if kind` chain in `engine.rs`. Matrix test reads the spec. | `chipwise-cam` registry and specs | F3, F2 | M |
| 6 | Behavioural hooks, one shared file per branch: targets, cutting model, metadata, finish and rest classification. Then the kind-literal guard test. | `operation_targets.rs`, `cutting.rs`, `job.rs`, others | F3 | M, several |
| 7 | Move `chain` to a library-tier crate. App lowering and posting call it. | `chipwise-gate`, `chipwise-cam/src/chain.rs`, `layers.toml` | F6 | M |
| 8 | Travel check in resolve with a located planning error. | camcore `resolve.rs` | F4 | S |
| 9 | `XyzA` into `RotaryChain` behind a differential test. Then remove the part-Z and no-rotary shortcuts that row 1 listed, one per branch. | kinematics, camcore `link/*` | F5 | M |
| 10 | First wrapped operation through the app: trace or contour with `Wrapped` orientation on `xyza-table`, shown in the Lab. This is the proof that the product path is axis-general. | `OperationFrame`, one adapter, UI orientation field | F1 | M |
| 11 | `PoseObstacles` from machine bodies, used by resolve and link checks. Pass certificates on `ResolvedPass`. | camcore, kinematics | F4, F7 | L |
| 12 | Split `PassResolver` by stage and group `LinkOptions`. Quiet window, adaptive thread owns it. | camcore `resolve.rs`, `link/options.rs` | F8 | M |

If only three happen, do rows 3, 5 and 10. Row 3 makes orientation a framework input, row 5 makes a strategy one definition, and row 10 proves both on the rotary.

## Earlier review and scope

Status of the Nov 30 extensibility review's findings at `82e353e`:

| Earlier finding | Status |
| --- | --- |
| H1 three chart abstractions | Fixed. `ChartGeometry` in geom, cone chart passes out of tree. |
| H2 passes cannot carry arcs or tabs | Fixed. Arc counts are gated from canonical to posted. |
| H3 contact projection hard-wired | Fixed. `Projection` has six modes including per-vertex and check-only. |
| H4 stock placeholder | Fixed. `PlanEnv::stock` is a `StockView`. |
| M1 strategy takes pipeline config, no registry | Open. Now F3. `OpInput.parameters` is still a string-to-number map. |
| M2 planner ignores travel | Open. Now F4. |
| M3 kinematics mixes dialect and shop data | Partly open. Now F5 and F9. |
| M4 axis policy has no pass context | Addressed by `AxisCtx` and `AxisEnv`, at the cost noted in F8. |
| G1 out-of-tree extension test, G5 gate crate | Done (`chipwise-gate-extension`, `chipwise-gate`). |
| L2 controller numbers in the toolpath | Open. F9. |

Scope. I read the plan, the earlier review, the settings design, and the camcore, kinematics, toolpath, stockview, gate and app-engine crates, and searched the rest. I did not build or run tests. I did not audit algorithm quality inside strategies, simulator accuracy, the web UI code, or performance. Counts of kind comparisons and file touches come from searches of non-test source and of history since Nov 29 in a shallow clone, so treat them as close, not exact. Adaptive on a cylinder chart is reported as absent because I found no test or code path for it, not because I ran it.
