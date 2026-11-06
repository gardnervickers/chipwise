# Recommendation search and explanations

The engine continues to choose DOC, WOC, surface speed and chipload within the
supplied ranges. No stock or toolpath input is required. Fixed ranges lock a
variable. The objective remains maximum material removal rate, including when a
finishing preset supplies the ranges.

Deterministic starting points now intersect DOC/WOC ranges with stickout, flute
length and cutter diameter. For the existing ballnose model, DOC samples also
include intersections of requested surface speed and machine RPM limits, plus
interior samples between those intersections. This fixes a reproduced narrow
feasible DOC interval missed by the previous minimum/midpoint/maximum seeds.
Random starts and local simplex refinement remain in place. Feasible seeds are
retained even if local refinement does not improve them. Every start is scored,
but the simplex refines only the 12 feasible starts that remove the most
material (`REFINED_STARTS` in `engine.py`), then restarts from the best cut so
far while that improves it, up to 20 times (`POLISH_ROUNDS`). Refining every
start cost about 4.4x the time, and polishing recovers cuts that a run stopped
short of at its iteration limit or against a limit such as deflection.

Tests compare recommendations with dense feasible grids for adaptive, slotting,
facing, feed-limited, power-limited and deflection-limited examples. These compare
search quality using the same cut evaluator. They neither validate physical
cutting accuracy nor prove global optimality. The acceptance floor is 98% of the
best grid MRR; the grid is not used on the production calculation path.

## Serialized result contract

`CutResult.as_dict()` adds `recommendation_diagnostics`. It is an object only on
successful `recommend_cut` results, including all-fixed requests, and therefore
on successful `calculate(...).result`. It is null for direct `evaluate_cut`
results, early invalid results, and failure `best_attempt` results. Existing
fields and their semantics are preserved.

Fields:

- `objective`: `maximize_mrr`.
- `search_method`: `fixed_evaluation` or `boundary_seeded_multistart_simplex`.
- `global_optimality_proven`: false.
- `optimized_variables`, `fixed_variables`: lists drawn from
  `surface_speed_m_min`, `chipload_mm`, `woc_mm`, `doc_mm`.
- `bound_proximity_fraction`: 0.02.
- `limits`: map described below.
- `scope`: `steady_cut_only`.
- `phase_feed_basis`: cutting=`steady_cut_model`; plunge=
  `strategy_scaled_heuristic` for milling or `drill_feed_per_revolution` for
  drilling; ramp and lead_in_out=`not_modeled`.

Each limits entry has `value`, `lower` (nullable), `upper`, `unit`, `source`,
`fixed`, `near_lower_bound`, and `near_upper_bound`. The keys are:
`doc_mm`, `woc_mm`, `surface_speed_m_min`, `chipload_mm`, `rpm`, `feed`, `power`,
`torque`, `deflection`, `doc_vs_stickout`, `woc_vs_tool`, and
`doc_vs_flute_length` (only when flute length is known).

Proximity uses 2% of the range width for two-sided ranges, or 2% of the upper
limit for upper-only limits, with a 1e-12 numerical floor. Fixed ranges set
`fixed=true` and both proximity flags false. Sources identify request, machine,
tool, or machine_at_recommended_rpm; they do not claim manufacturer provenance.
Chipload's unit is mm; interpret per tooth for milling and per revolution for
drilling using existing feed diagnostics. Torque's upper limit is evaluated at
the recommended RPM and includes machine scaling.

UI examples: “DOC fixed at 1 mm”, “DOC near requested maximum of 3 mm”, or
“Torque near available limit at this RPM”. Several flags may be true, or none.
Do not say a flagged constraint alone caused the optimum or that relaxing it
will necessarily improve the result. The older `limiting_constraints` field
still ranks the top three utilization values for compatibility; it does not
establish that those limits are active.

## Mixed cutting and entry phases

One operation may contain steady cutting, linear ramps, helical ramps, plunges
and linking motion. The current cutting result validates only its steady-cut
model. Milling `plunge_mm_min` is a strategy-scaled heuristic; no ramp-load
model exists. The adapter's ramp=plunge and 60% lead feeds must not inherit a
“validated” label from `result.valid`.

Proposed next adapter contract: preserve an explicit baseline feed independently
for each phase, with its parameter source, units and feed reference. Mark each
phase as preserved, heuristic, calculated, or missing. Cutting optimization can
change the cutting feed while entry feeds retain their explicit values. A future
calculated entry feed needs tool center-cutting/ramping capability, applicable
manufacturer feed/angle limits and entry geometry. The helix utility can convert
feed references when pitch and diameter are known; it cannot supply the missing
cutting-load or tool-capability model. This phase proposal is not an implemented
entry optimizer, and no new required inputs are added in this change.
