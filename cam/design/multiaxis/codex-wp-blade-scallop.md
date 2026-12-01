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
