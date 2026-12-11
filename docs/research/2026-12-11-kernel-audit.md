# A composable CAM kernel for desktop multi-axis machines

11 December 2026 · Source reviewed at f838fa76, landed in f7d8b1ab. The changes below are a separate local candidate. This review covers the Rust host, planning, stock, kinematics, posting and acceptance paths. Its evidence is source and headless tests.

## What a slicer developer should be able to do

Open one part, plan it on two machines in the same process, then change just how one surface is swept. The host should be able to explain where the tool cannot reach, compare remaining stock and cutting time, and show exactly which motion the chosen controller will execute. Replanning after an edit should agree with a fresh run for the same inputs.

The first milestone should be an indexed part with two setups, a fixture and a pocket. Change the facing traversal and then the index independently. The first edit should preserve the setup and its fixture. The second must invalidate every downstream result that depends on pose or incoming stock. Keep an explicit user-selected angle per indexed path. Add continuous finishing on a freeform patch once the host can explain why a particular joint path was chosen.

## Findings and changes

### One way to replace a strategy · #375

The public camcore Strategy trait had no implementations in the tree. The host used NextPlanner through a fixed registry. The candidate removes the idle trait, exposes the production planner through chipwise::strategy and lets EngineOptions hold a registry per engine. This is a breaking source change for direct users of the old trait and exhaustive options literals.

The executable client in [strategies.rs](../../crates/chipwise/tests/strategies.rs) uses only the public library. It delegates to the default facing planner, intercepts its PlanChain call, and wraps the pattern to reverse rows within each depth. OpInput::with_pattern keeps the authored selection. The wrapper forwards prepared motion, audit and removal callbacks to the replacement. A new pattern still owns its own semantics, including any intentional removal of design material.

Ordinary registration recomputes. A provider opting into reuse must account for every input it reads, including external settings. Compare two engines on the same document in both orders, with final stock retained and discarded. Require distinct NC between strategies and identical NC and finding IDs on repeat and fresh custom runs. This checks a small substitution. A full cone chart and axis policy through the host, arbitrary new operation schemas and per-engine machine catalogs (#168) remain open.

### Clearance belongs to a specific resolution · #386

The split pipeline let an arc checked in one scene keep its fast path after a fixture was added at the midpoint. The regression in [curve_passes.rs](../../crates/chipwise-camcore/tests/curve_passes.rs) failed before the fix. The candidate keeps the shortcut inside an uninterrupted resolve_and_link call with one environment and unchanged pieces. Three host paths now use that call and still receive diagnostics. Supplied arcs go through normal linker checks. Stock checks still depend on execution order.

The split API assumes straight cuts have already been resolved against the current fixed scene. Callers changing obstacles must resolve again. A future API should distinguish editable geometry from the result of an uninterrupted check, or make the split call internal once edited chamfer and rotary consumers can move.

## Where to invest next

1. **Make host and gate execute the same job (#387).** Compare chipwise-cam/src/chain.rs with chipwise-chain/src/lib.rs. They share planning but assemble lowering and posting inputs separately. Capture incoming stock, tool, inferred or explicit start, index and pivot in typed inputs. First compare the same two-tool indexed example with warm and cold caches. Then move the common orchestration into the chain crate and delete the duplicate. Keep independent NC decoding and stricter acceptance assertions outside it.
2. **Carry joint choices to the emitted path (#38, #43).** pose_clearance.rs tests a seeded inverse solution. An unavailable solution can yield no contact, with admissibility checked elsewhere. lower_select.rs can choose another winding. Exercise an A/C limit where the first solution cannot continue. Compare realized joints against the branch checked for clearance. Extend the pass-wide search in axis/accessible.rs with branch continuity costs and explicit unreachable results. This is a risk identified by inspection, with no reproduced collision.
3. **Measure the controller path (#33, #158, #361).** tcp.rs predicts movement from endpoints while tcp/emit.rs compares transformed, rounded coordinates. The host timing path supplies no spline flags and tcp/stretch.rs uses decoded ones. Test sub-grid moves, offsets and spline transitions before changing timing. Use emitted move metadata for estimates and independently decode for verification. Preserve the different starting states of nominal and commanded replay.
4. **Make strategy quality measurable (#388, #378).** chipwise-camcheck/src/metrics.rs leaves engagement and air cutting empty. Replay decoded moves chronologically against stock before each cut. Run a slot twice, then tilt the tool. The second pass should measure air. Splitting a move should preserve duration-weighted statistics within documented sampling error. Label sampled peaks as estimates. Compare elapsed planning time, remaining material, gouge, air time and engagement together before selecting a faster strategy.

## What to keep

Keep the tri-dexel stock model, recorded stock reads and pass-wide axis search. The Wavefront adapter in cam/spikes/s5-front is live production code. Its planar section assumptions deserve explicit capability checks before extending it to other charts. Use the freeform evaluator (#377) to compare curvature-dependent spacing against constant spacing on the same patch, with measured scallop height and planning cost. This is a useful second external strategy once the indexed benchmark is repeatable.
