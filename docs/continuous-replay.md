# Check stock along a replay

Use `Engine::verify` when a later setup depends on an earlier one. For each
`Simulation`, read `posted()`, `stock_chain_complete()` and
`continuous_stock()` together. They answer different questions.

| Question | What to read |
| --- | --- |
| What moved? | `posted()` means the posting succeeded and replay used decoded NC. A rejected post can still show a lowered preview. |
| What stock entered this setup? | `stock_chain_complete()` tracks posted replay coverage. A replay gap can leave only a local sampled simulation from the blank. A missing original solid or incompatible predecessor leaves the continuous result unresolved. |
| Did the moving assembly clear stock? | `continuous_stock()` reports the checked move count, retraces, landings, covered level feeds, confirmed contacts and unresolved moves. `is_clear()` requires a complete, nonempty check without any contact or uncertainty. |
| Is this program eligible to post? | Use the release decision for this exact document, plan and verification. The assembly check alone cannot approve a job. |

A contact has a strict common point inside actual modeled material and the
specified component during the movement. Its finding uses the existing stock
collision code and severity. An unresolved check has code
`replay.stock_uncertain`, class `Inconclusive` and a nonblocking note. A
positive stock allowance creates no new hold. Sampled collisions, gouges,
fixtures, machine checks, missing programs and review requirements keep
their own release rules. An empty sampled collision list, or a successful
release, cannot answer a continuous measurement.

For a suspect move, use each `StockIssue.index` in the supplied motion stream
to retrieve its tool, operation and one-based physical line when present.
Several pieces of a cycle may share a line. `span` brackets the issue in
geometric progress, and `progress` locates a witness when available. Use the
same move's `time_at` for its replay time. Inspect `component` and
`StockOutcome` to distinguish a material point in setup mm from an
uncertainty reason. Counts are by move. The diagnostic list is bounded to
256 representatives. The normal findings list groups repeated uncertainty
by operation and component.

The Workbench issue for `replay.stock_uncertain` has
`status = "unresolved"`. It carries the operation, physical line,
canonical source and tool part when available. Its reason names the
one-based replay move and cause. Its time points at the start of the
unresolved span. No contact coordinates are inferred. The nested
`findingEvidence` keeps the producer's time when the display retimes
the issue onto playback. Confirmed interference keeps the existing codes
`replay.rapid_into_stock`, `replay.rotary_rapid_into_stock`,
`replay.noncutting_feed_into_stock` and `replay.tool_contact`.
A continuous-only hit carries the actual witness in setup coordinates.

## Measure the right instant

Choose the cursor type for the stream being displayed. For a posted setup,
`simulation.stock_at(DecodedCursor::Before(i))` binds all moves strictly
before move `i`. On lowered playback use `playback.stock_at(PlannedCursor::Before(i))`.
The cursor types live in `chipwise::replay`.

* `Through(i, u)` includes the move from zero through `u` in the closed
  range 0 to 1 of `JointMove::pose`. Zero includes the starting pose, even
  for a stationary cut. The next move may use another tool.
* `End` includes the whole stream. `PlannedCursor::from_playback_clock`
  translates the playback move-index clock. An integer includes the start
  of that move, except the terminal count maps to `End`.
* The API accepts no elapsed-time cursor. Neither normalized duration nor
  a physical line number specifies progress. Events at equal times retain
  their program order. Controller timing estimates do not change this clock.

Keep the bound `StockAt` alive while inspecting. Its key covers the source
kind, program and clock, move parameters, frame, tools, machine, original
seed, prior stages, remounts and cursor. For batched measurements open an
`inspection` session with the host's generation, limits and cancellation
flag. Check the returned report against the current request and generation
on delivery, including after undo. Discard canceled or superseded results.

## Independent decoded motion

A host with a known starting `chipwise_dexel::stock::proof::Prefix` can use
`chipwise::replay::verify_stock_motion` directly. Supply the kinematics,
ordered decoded moves and the complete assemblies indexed by those moves.
For example, start from `stock::seed::shape` for an analytic blank, decode
and bind tool numbers, and include all previous cuts and intervening
travel in order. The function only checks the stream supplied. A host
must reject a truncated decode and bind its own program identity.

The check tests the entire assembly on rapids and noncutting feeds, and
the noncutting parts throughout cutting moves. It checks before appending
each interval. Only eligible earlier cutting interiors can prove absence.
An exact axial withdrawal over a matching cut may establish no new
penetration of the cutting part without positive clearance. On a rigid
table-only machine, an explicit fed retract immediately after a cut can
prove axial motion from the unchanged transverse and rotary command
coordinates. It must share the exact lower station, tool and gauge.
Rounding the two transformed endpoints separately can obscure this
relation. A nearby command cannot establish it. Rapid axial
re-entry needs a declared chip-clearing peck and the same geometric proof.
In an oblique TCP drill, the return through the bore follows the rounded
plunge stations in reverse. This includes R, re-entry and breakthrough
feed changes. A declared return can use zero cutter gap only where the
actual decoded poses are covered by the earlier cut. The leg above R
still needs independent clearance.
A linear axial feed explicitly marked as a link may also land on a proved
matching floor between earlier swaths. A level feed link needs coverage
of both end caps and the entire intervening strip. After a lift from an
exact matching endpoint, a flat cylindrical cutter aligned with a
coordinate axis may use a lower strip covered entirely by projected
swaths and matched end caps. Only the actual commanded floor or landing
can also use a recursive volume check to fill gaps. Any exposed height,
including the seam at the old flute top, must clear independently.
An explicit linear
fed retract at fixed orientation may depart obliquely when the earlier
matching cut accounts for every possible overlap with the blank.
The `withdrawals` count identifies this case. A rapid cannot use either
floor relation or this departure rule.
All these relations require a matching assembly and gauge and exclude
controller compensation runs. The shank and holder still require separation.
The verifier checks interference at zero requested gap. Planning can
require a larger clearance.

The bound follows the nominal commanded rigid chain in setup coordinates,
including unwrapped rotary interpolation, arc direction, spline geometry
and gauge length. It carries tip deviation and each assembly band's angular
reach. A complete ball can use the tighter curve of its center. These are
bounds on the declared path and original triangle or analytic blank. STEP
tessellation error, controller-managed tool-change routes, path blending,
unspecified wear, runout, deflection and registration errors are outside
the claim. The standard decoder uses nominal zero wear for an unspecified
register. An unsupported geometry or exhausted search cannot grant clearance.

The host rebuilds a temporary prefix from shared immutable motion. No sampled
grid, planner approval or cached contact-free verdict supplies it. Automatic
verification allows 64 MiB of prefix and query storage and 67,108,864 units
of work per setup, after preparing its incoming stock. The clearance queries
on one move share at most one sixty-fourth of that work. A final strict
check on a straight travel move can spend its remaining allowance,
including any portion unused by a floor or withdrawal check. Smaller
interval limits leave room for refinement on curves and cuts. A local limit
can leave one move unresolved while verification continues to later moves.
Stop reasons distinguish missing history, unsupported geometry,
potential contact, precision and resource limits. Cancellation returns no
evidence. The G-code CLI reports the same independent check under
`continuousStock` and separates `sampledCollisions` in its summary.

Within one engine, `ReplayMemo` keeps up to 16 completed decoded audits
in 512 KiB. Their geometric keys include the actual ordered commands,
interpolation, tool assemblies, gauge lengths, roles, compensation,
machine, frame, original seed and every handoff. Matching a plan alone
cannot recover an audit. A feed edit can reuse geometric evidence when
it changes only the rate of progress along the same commanded motion.
The key keeps the feed mode, positive feed eligibility and exact rates
where compensation or blend allowances apply.

The source key still includes the full program and exact time laws.
A reused contact carries its geometric progress. The current replay maps
that progress to the new time and rebuilds findings and release decisions.
Unavailable sources, interrupted checks and fallback playback supply no
cache entries. The audit statistics describe the original checks. Inspect
`trace_stats()["continuous_stock"]` to distinguish hits from fresh checks.

## Reproduce a clearance failure

[Issue #632](https://github.com/gardnervickers/chipwise/issues/632) has two
different reproductions. Keep them separate when comparing builds.

* The [cycle linker test](../crates/chipwise/tests/stock_clearance_routes.rs)
  uses four Ø4 cuts around a 4 × 4 × 1 mm blank. At Z0.125 their centerlines
  run along X or Y equal to −0.1 and 4.1. A 0.2 mm square pillar survives.
  A 0.5 mm sampling grid can miss it in all three directions. The
  [old drilling program](../crates/chipwise/tests/stock_clearance_frozen_replay.rs)
  crosses it on line 10 at Z0.625. Check this same motion against a real gap
  and against a pillar with the supporting layer removed.
* The [public Engine test](../crates/chipwise/tests/stock_clearance_engine.rs)
  registers the stock preparation as a strategy and uses the built-in drill.
  The planner fits its own grid. It avoided the larger pillar on the original
  build. A narrower pillar between those rays survived at X and Y from
  2.0035 to 2.0106 mm **after** output rounding. The original program crossed
  that material on line 36. The
  [captured program pair](../crates/chipwise/tests/stock_clearance_engine_replay.rs)
  keeps all 18 decoded moves for each case. It tests the actual old programs
  even after the planner has learned to take a higher route.

Run these checks from a checkout containing the tests with the
[workstation runner](integration.md#run-from-the-mac).

```sh
python3 scripts/workstation.py -- cargo test --locked --profile quick -p chipwise \
  --test stock_clearance_routes --test stock_clearance_frozen_replay \
  --test stock_clearance_engine --test stock_clearance_engine_replay \
  --test continuous_inspection --test stock_gauge
python3 scripts/workstation.py -- node scripts/workbench-browser.mjs \
  cam/workbench/tests/browser/stock-section.browser.mjs
```

The [bore gauge](../crates/chipwise/tests/stock_gauge.rs) is a separate
consumer. Two cuts can leave identical final stock but different material
at the same intermediate cursor. Compare the leading and trailing segments
of a chord through the bore, the total material on that line and the gap
between the two walls. The gauge must also recognize a fully solid chord
and withhold a strict answer when the line is tangent.
