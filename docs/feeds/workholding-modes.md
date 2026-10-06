# Workholding presets

`calculate(..., workholding_mode="normal")` and
`RecommendationRequest.workholding_mode` accept `normal`, `gentle`, and
`very_gentle`. Both CLIs expose `--workholding-mode`; the agent CLI also accepts
the JSON request key. Omission defaults to Normal.

Normal follows the existing optimizer path with the same numerical constraints,
objective, starting points and random seed. Its numeric behavior is unchanged.
Successful results add mode metadata. Existing aggressiveness remains an adapter
input that shapes the normal envelope before this engine policy is applied.

Gentle first computes the Normal recommendation at identical inputs. It then
sets estimated cutting-force and deflection caps to 60% of that recommendation.
Very gentle uses 35%. These fractions are engineering presets, not measured
clamp ratings or guarantees against chatter, noise, movement or chip welding.
The force and deflection estimates themselves use the existing scalar model.

The engine maximizes removal rate inside the reduced envelope. It retains the
supplied chipload and cutting-speed bounds, and limits RPM and total programmed
feed to the Normal recommendation. It may change DOC/WOC, speed and chipload
within those constraints. A retained chipload floor is only as good as its source;
the engine does not establish a universal minimum chip thickness.

The reduced force constraint is explicit (`CutConstraints.max_cutting_force_n`)
and is enforced during candidate evaluation. Constant-diameter DOC seeds include
force-bound intersections to reduce the chance of missing a narrow feasible
region. This is a numerical search improvement, not a global optimality proof.

Presets support flat_endmill, single_flute_endmill, bullnose_endmill and face_mill
when ballnose=false. Drills, spots, ballnose and other geometry reject non-Normal
modes. The proposed Fusion adoption is initially adaptive, face and contour;
boring, ramp/plunge phases and baseline-only operations need separate policies.
The reusable core cannot infer the operation family from a tool alone.

If locked dimensions or lower bounds prevent load reduction, the engine returns
NoValidCutError (or calculate.result=null and calculate.error text). It suggests
allowing smaller DOC/WOC or using Normal. It does not fall back to Normal or lower
chipload/speed below requested bounds. An infeasible Normal baseline remains an
infeasible request. Unknown mode strings are rejected.

## Result contract

`workholding_diagnostics` is present on successful recommendations. It is null on
direct candidate evaluate_cut results and failure best_attempt results.

Normal: `{mode: "normal", applied: false}`.

Gentler results include:

- mode, applied=true, force_budget_fraction (0.60 or 0.35).
- max_cutting_force_n, max_deflection_mm, max_rpm, max_feed_mm_min.
- baseline: cutting_force_n, deflection_mm, mrr_cm3_min, rpm, feed_mm_min,
  doc_mm, woc_mm from the same-input Normal recommendation.
- force_ratio, deflection_ratio, mrr_ratio: selected value divided by baseline.
- scope="steady_milling_only", workholding_capacity_verified=false.

For example, report estimated force reduction as 100*(1-force_ratio) percent and
removal-rate reduction as 100*(1-mrr_ratio) percent. Removal rate is not operation
runtime: additional passes, entries and linking motion are not modeled.

`recommendation_diagnostics.limits.cutting_force` and utilization key
`cutting_force` are added only when a force cap exists. Failed candidates can have
violation `cutting_force_max`. Existing load and geometry limits still apply.
The high-level CalculationOutcome.request records the selected mode and original
request; effective limits after the baseline comparison are in result diagnostics.

UI should show one three-position Workholding control and keep aggressiveness
independent. Unsupported operations must disable the control or clearly identify
Normal as the only applicable level. Reset can restore Normal. No engine setting
writes to a machine configuration or proves physical workholding capacity.

Tests cover Normal equivalence, level ordering, actual caps, chipload/speed floors,
RPM/feed ceilings, locked-cut failures, unsupported geometry, force validation,
public calculate and CLI exposure. Non-Normal modes perform two optimization
runs, so they can take longer to calculate; Normal does not incur a second run.
