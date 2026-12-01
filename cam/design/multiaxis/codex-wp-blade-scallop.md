# Brief: blade scallop cycle time and barrel block count

This branch is the barrel-tools work (`wp-barrel-tools`, not yet on main)
merged with the latest main. Two problems, both already diagnosed below.
Verify the diagnosis, then fix the root cause, not the symptom.

## 1. Blade LeadLean scallop test: 1.07e6 s achievable cycle time

`crates/chipwise-cam/src/engine/tests/surface/scallop.rs`,
`scallop_blade_lead_lean_posts_and_replays` is `#[ignore]`d. Its only
failing gate is `cycle-time/achievable` = 1,074,254 s against 1,800 s.
Per-move breakdown of the lowered program (xyzac-table-table, iso-tcp),
measured by me:

| Kind | Moves | Achievable s |
|---|---:|---:|
| Cut | 37,683 | 1,217 |
| Plunge | 5,705 | 701,209 |
| Retract | 5,705 | 257,171 |
| Ramp | 172,254 | 73,818 |
| Lead | 5,705 | 37,830 |
| Link | 26,373 | 1,988 |
| Rapid | 11,464 | 1,022 |

The longest moves are each a ~137 mm Plunge at F60 (about 137 s each).
So the path is split into 5,705 pieces, and every entry descends from the
stock support height (`Checks::stock_top`, from the analytic rectangular
blank) to the finished surface at plunge feed, then retracts at feed. The
test plans a finishing operation against the raw rectangular blank, so the
linker correctly treats the whole descent as in-stock. Cutting itself is
1,217 s.

Fix, in order of importance:

a. **Incoming stock for finishing.** A finishing operation on this blade
   must be planned and verified against the stock a preceding operation
   leaves, not the raw blank. Give `chipwise-gate::Slice` (and its planner
   and simulator stages) a generic way to supply the incoming stock state:
   for example an optional preparation toolpath replayed first (the barrel
   branch already has `prepend_stock_preparation` / `prepared_ball_case`
   in `crates/chipwise-camcheck/src/coupon/blade.rs` for the simulator), and
   the planner's `StockView` built from that replayed stock (the
   in-process/dexel stock view used by the app engine, see
   `chipwise-stockview`/`chipwise-sim` and the engine's operation cache),
   so linking certifies entries against the prepared stock. Reuse
   existing machinery; do not invent a fake near-net stock unless it is
   conservative (it must never claim air where material remains).
b. **Fragmentation.** Find why the scallop rings on the blade split into
   5,705 pieces (passes × splits). Check the split reasons in the resolved
   passes (plan stats / `SplitReason`), for example `TiltAway` collision
   response changes beyond `reposition_axis_change`, admissibility, or
   stock-driven splits. Fix the cause if it is a defect (for example
   splits where a stay-down link would be valid); if a split is legitimate,
   record why.
c. **Retract at feed.** Check that retracts leave at feed only as far as
   needed to clear stock (then rapid), per the linker's documented
   semantics. If the full retract is fed because the raw blank surrounds
   the tool, (a) fixes it; if not, fix the linker.

Then un-ignore the test. Its gates (including `cycle-time/achievable` at
the existing 1,800 s limit) must pass without loosening any threshold. If
a legitimate remainder still exceeds 1,800 s, stop and report the
breakdown instead of changing the limit.

## 2. Barrel finish ~21% slower than ball under joint limits

`cam/acceptance/metrics/barrel/README.md` and
`blade.posted.fast.baseline.json`: on the prepared blade, the barrel
finish is 1,766.8 s vs ball4 1,458.4 s with 45 vs 53 passes and similar
cutting length (3,298 vs 3,323 mm), but 25,965 vs 12,773 points. The shared
timing in `crates/chipwise-kinematics/src/lower_timing.rs` is exact-stop
per block (each block accelerates from and decelerates to rest), so time
grows with block count: about 0.068 s/block (barrel) vs 0.114 s/block
(ball). Confirm, then find why the barrel path has twice the samples (the
curvature-matched policy's sampling, the pattern's sampling, smoothing or
subdivision) and reduce the block count where the tolerance budget allows:
for example merge consecutive samples whose tip chord and axis change stay
within the existing tolerance and angular limits, or sample the policy at
the same density as the ball when curvature allows. Do not change the
timing model's exact-stop semantics in this package (that is a separate
decision); do not loosen tolerances. Report the new barrel and ball
numbers. If there is no cheap win, report why.

## Generality and rules

Generic, no machine- or blade-specific code in library crates. Forbid
unsafe, missing_docs, no panics on bad input, deterministic, typed errors.
Existing baselines must not move unless explained per number in the
commit message. Timing asserts only under `CHIPWISE_ENFORCE_PLAN_BUDGET=1`.

## Deliver

Commands with results via
`nix develop ~/src/github.com/gardnervickers/chipwise -c ...`: build
`--workspace --locked`; tests for gate, cam, camcore, camcheck,
kinematics; clippy `--no-deps`; fmt on changed crates; layers; then
`scripts/check.sh --fast` (NOT the full check.sh). Two to four robo-git
commits on the current branch including this brief (do not push). Summary:
before/after per-kind breakdown for the scallop test, split reasons and
counts, barrel vs ball before/after.

## Follow-up: evaluate against the jerk-limited model and spline output

Done above: 5,705 → 61 pieces, achievable (exact-stop) 2,353.62 s, test
still ignored at 1,800 s; barrel 1,181 s vs ball 1,458 s. Main now has
spline spans (`native_splines` in camcheck `L4Options`, `Span::Spline`) and
a jerk-limited look-ahead estimator (`cycle_time_jerk_s`, opt-in gate
`cycle-time/jerk-limited`, `jerk_time::estimate`). This branch is merged
with that main.

1. Evaluate the blade scallop finish (both 5-axis profiles, both TCP
   dialects where the gate runs) under the jerk-limited model, with linear
   output and with native spline output. Report exact-stop and jerk-limited
   times for each, and the per-kind breakdown.
2. If the jerk-limited estimate (with or without splines, whichever the
   test enables) is under the existing 1,800 s limit, un-ignore
   `scallop_blade_lead_lean_posts_and_replays` and make it gate on
   `cycle-time/jerk-limited` at 1,800 s (keep the exact-stop number
   recorded but not gated for this test, with a comment saying why). Do
   not change the limit or the default gate for other cases.
3. If still over, keep it ignored with the real numbers in the ignore
   reason, and report what dominates.
4. Also report the barrel and ball blade finish under the jerk-limited
   model.

Same rules and deliverables as above; one or two more robo-git commits;
`scripts/check.sh --fast`; do not push.

### Posted timing results

The scallop measurements cover the finish after the same Ball4 preparation
replay, at the existing 0.22 mm pitch. Exact-stop totals come from independent
NC readback. The per-kind exact-stop times come from the lowered moves. The
jerk-limited breakdown attributes each segment's time after the full-program
look-ahead pass, preserving the junction speeds through move-kind changes.
Both TCP posts use exact path (`G61`), so the estimate uses zero blending
tolerance. The model retains velocity caps from lowering and applies Cartesian
acceleration and jerk limits. Rotary motion enters this estimate through its
velocity caps.

The two-dialect AC probe used the original blank as a conservative obstacle
for reposition lowering. Planning, linking and finish replay used the
prepared stock. The standard prepared-stock AC/ISO gate reproduced the
exact-stop total, jerk-limited total, block counts, and times by move kind.

The prepared finish resolves 60 guides into 61 pieces on both profiles,
with one outgoing `AxisCorner`. The raw-blank run had 5,705 pieces, with
3,885 outgoing `PolicyDiscontinuity` and 1,760 outgoing `AxisCorner`
labels.

| Profile | TCP dialect | Exact stop (s) | Jerk limited (s) |
| --- | --- | ---: | ---: |
| `xyzac-table-table` | `iso-tcp` | 2353.620 | 2973.024 |
| `xyzac-table-table` | `linuxcnc-tcp` | 2353.620 | 2973.024 |
| `xyzbc-head-table` | `iso-tcp` | 2348.231 | 2958.844 |
| `xyzbc-head-table` | `linuxcnc-tcp` | 2348.231 | 2958.844 |

With `native_splines` enabled, each post emitted zero native spline blocks.
The enabled and default NC files matched byte for byte for each row, so both
output selections have the times shown above. The current LinuxCNC native
`G5` path requires a three-axis XYZ profile and constant-Z work coordinates.
ISO TCP uses the linear output for this operation as well.

| Move kind | AC blocks | AC exact stop (s) | AC jerk limited (s) | BC blocks | BC exact stop (s) | BC jerk limited (s) |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Cut | 36,886 | 1928.083 | 2363.782 | 36,886 | 1927.856 | 2363.782 |
| Lead | 122 | 134.207 | 137.191 | 122 | 134.207 | 137.191 |
| Link | 1,146 | 152.550 | 305.138 | 1,124 | 147.727 | 290.958 |
| Rapid | 274 | 138.780 | 166.913 | 274 | 138.441 | 166.913 |

The fed ramps are tagged `Lead`. The prepared program has zero `Plunge`,
`Retract`, and `Ramp` blocks. Exact path requires a stop at non-tangent
chord junctions in the jerk model. The short cutting chords account for
about 80% of the jerk-limited total, and cutting alone exceeds 1,800 s.
Both ISO TCP stock replays passed the other gates. The test remains ignored
at the existing limit.

### Prepared Ball4 and barrel finish

The existing barrel comparator posts the common preparation and
`blade-finish` together. The exact-stop values are the decoded finish window.
For the jerk estimate, the clock through the last finish move is reduced by
the clock immediately before the first finish move. The estimator flushes its
look-ahead at the operation boundary, so the preparation contributes no
carry-through speed. ISO TCP and LinuxCNC TCP agree to the shown precision.

| Profile | Cutter | Exact-stop finish (s) | Jerk-limited finish (s) |
| --- | --- | ---: | ---: |
| `xyzac-table-table` | Ball4 | 1458.386 | 1125.561 |
| `xyzac-table-table` | Barrel | 1181.295 | 1201.708 |
| `xyzbc-head-table` | Ball4 | 1458.386 | 1125.561 |
| `xyzbc-head-table` | Barrel | 1181.027 | 1201.638 |

The barrel is about 19% faster on the exact-stop clock and about 6.8% slower
on the Cartesian jerk clock. Both estimates use the same posted paths.
All eight full stock replays passed the frozen comparison baselines.

### Validation

Commands ran through `nix develop ~/src/github.com/gardnervickers/chipwise -c <cmd>`.

- `cargo build --workspace --locked` passed.
- `cargo test --locked --profile ci -p chipwise-gate -p chipwise-cam
  -p chipwise-camcore -p chipwise-camcheck -p chipwise-kinematics` finished
  with 449 passed and 24 ignored.
- `cargo clippy --workspace --locked --no-deps`,
  `cargo fmt -p chipwise-cam -- --check`, and
  `python scripts/check_crate_layers.py` passed.
- A fresh filtered CAM test build reported the updated ignore reason.
