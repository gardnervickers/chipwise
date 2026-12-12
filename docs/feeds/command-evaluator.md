# Cutting physics at a commanded feed

[The Rust evaluator](../../crates/chipwise-feeds/src/physics.rs) implements fixed-axis milling and drilling from known contact (#416, #502). [Programmed replay](../../crates/chipwise-feeds/src/programmed.rs) covers the existing calculator operations (#414). [The standalone load utility](../../crates/chipwise-loads/README.md) replays native toolpaths using StockView and offers local feed suggestions (#417). Automatic scheduling (#82) remains future work.

## Decision

Keep one Rust load model. Give it the actual motion and a description of material in contact. The operation optimizer chooses a strategy and candidate dimensions. A scheduler working on an existing path may choose rates, but it cannot change the cut width or depth by editing a feed. If the path cannot meet a constraint, return the location and cause to the planner.

Today `evaluate_programmed_cut` evaluates a steady cut at explicit RPM and tool-center feed. The contour-to-center ratio is center distance divided by contour distance over the same time. A straight cut uses 1. For a helix specify which distance includes axial motion. The returned feed refers to the contour. Machine limits use the center rate. Use `command_status()` and `command_violations()` for an edited cut. The older `valid` field also includes search bounds. A positive status only describes limits supplied to this model. The STEP notice retains its separate deflection policy.

The cutting API uses the profile snapshot directly, independently of recommendation bounds. It separates three operations.

| Operation | Inputs | Outputs |
| --- | --- | --- |
| Prepare | Snapshot of cutter and assembly, material coefficients, calibration, spindle curve, selected range | Checked immutable model with explicit units, identities and applicability |
| Evaluate | Model, contact at one station, physical motion | Predictions and coverage, including quantities that exceed a limit |
| Assess | Predictions, commanded motion, process and machine limits | Signed margins, unavailable checks, warnings and controlling constraints |

Search and scheduling should use the same evaluation and assessment. Put objectives, material advice, finish preferences, compensation and fallback rules in their callers. A chip target can generate a feed. Replaying that feed cannot apply thinning a second time. Use typed limit identifiers internally and format diagnostics only when exporting a result.

## Supported cutting geometry

The analytic lateral model describes a fixed-axis milling edge at constant spindle speed. The cutting envelope can be cylindrical, conical with a cylindrical shoulder, or circularly blended into the flank. The same integration handles flat end mills, square and profiled face mills, ball noses, bull noses and chamfer mills. The simple width/depth input requires a cylinder. Other profiles need actual angular contact by height. Assume a rigid stock and tool path, equally spaced teeth, negligible runout, quasi-static forces, negligible change of engagement over one tooth period and small advance relative to cutter radius. Estimate worst phase over a revolution. The model does not predict chatter, fixture slip, elastic redistribution of stock or chisel-edge extrusion.

Use `Contact::Surface` for plunges, ramps and drills. `PreparedCut::from_profile` accepts sampled cutting surfaces of a supplied revolved tool, including tapers, barrels and undercuts. The caller must provide its actual cutting envelope. A reduced-neck thread head approximates the envelope only and cannot resolve individual thread teeth. Drill feeds must advance axially into the stock. Sampled surfaces provide estimates only and receive no automatic rate suggestions.

A strip follows the profile by Δz toward the spindle and signed Δr outward. Bottom faces run outward and top faces inward. With signed axial fraction u and lateral fraction v = √(1 − u²), integrate the positive part of v cos(θ) Δz − u Δr over occupied angles. Divide by strip length for normal chip advance per unit feed per tooth. Multiply by mean endpoint radius for swept area on axial and mixed moves. A complete axial pass from pilot radius r to R removes π(R² − r²) per unit travel. Curved strips are chord approximations with midpoint helix phase. Refine sampling to check convergence.

Estimated mean thrust magnitude uses half the tangential force weighted by the absolute axial component of the surface normal. A fully engaged symmetric axial cut with multiple teeth cancels transverse beam loading while retaining torque and scalar tooth force. This approximation omits runout, web forces and individual insert geometry. The optional machine thrust limit applies to the estimate. No physical calibration is implied.

For an insert cutter, the flute count is the number of cutting inserts. With no other insert data the face mill has a square shoulder. CAM defaults its helix to zero. A conical rim requires a tip diameter and cone angle. A half angle α measured from the axis gives an entering angle of 90° − α. A rounded edge requires its corner radius. An angle and a corner blend together require more geometry than this model accepts. No individual insert runout or insert-specific force coefficients are inferred.

For each height z, let r(z) be the radius and ds the meridional length. The radial component q = dz/ds scales chip thickness to q times the tooth advance times cos θ. The added edge length cancels q in the projected force integral. We integrate r(z) dz for removed area and ds for mean chip thickness over each signed contact interval. The maximum uses the greatest radial normal within the interval. The effective radius for converting mean power to force is the projected-force-weighted mean of r(z), assuming one specific energy at the station mean chip thickness. The helix has constant lead based on nominal radius. Engagement angles are sampled at each band midpoint. Narrow contacts can be missed. These are quasi-static estimates, particularly near a ball tip where cutting speed approaches zero.

## Rust interface

```rust
use chipwise_feeds::physics::{Band, Contact, Limits, Motion, PreparedCut};

let model = PreparedCut::new(&profiles, None)?;
let bands = [
    Band { z_from_tip_mm: [0.0, 1.0], arcs: &[[-0.5, 0.3], [0.6, 0.9]] },
    Band { z_from_tip_mm: [2.0, 3.0], arcs: &[[0.2, 0.8]] },
];
let station = model.station(Contact::Lateral(&bands))?;
let prediction = station.evaluate(Motion { rpm: 2000.0, center_mm_min: 180.0 })?;
let assessment = prediction.assess(&Limits {
    max_force_n: Some(100.0),
    ..Limits::default()
})?;
```

These example numbers illustrate the API. For multiple spindle ranges pass a unique range name instead of `None`. A station borrows the prepared model and retains only integrated geometry. Preparing the geometry examines the events of all arcs over a tooth pitch and costs quadratic time in the number of leading intervals. Replaying rates at that station costs constant time in the number of intervals. Use `model.evaluate(motion, contact)` for a single command.

Each interval follows rotation, starts within ±2π and ends at a larger unwrapped angle up to one turn later. The helix lags by `z tan(helix) / R` radians. Radius comes from the cutter. Unlisted axial spans must be known clear. Use `Unresolved` for partial evidence and `Unsupported` for motion outside the model. Only explicit `Air` returns known zero loads without a chip floor. Empty, overlapping and trailing-only contact cannot establish clearance.

Machine checks always apply. Process constraints are opt-in, including deflection. Chip bounds refer to the maximum instantaneous thickness. Negative slack indicates excess in the limit's native units. The controlling check has the smallest fractional slack among known checks. Known violations take precedence over missing predictions, so inspect coverage even on failure.

The current force estimate sums scalar flute loads before maximizing over phase. The stepped beam uses a single load at the tangential-force-weighted centroid. This preserves gaps in the chip integral and phase calculation but approximates where the peak acts. The holder moment, stress and deflection are estimates. Directional envelopes require further modeling.

## Stock adapter contract

Station preparation validates finite dimensions, ordered non-overlapping bands and signed angular intervals. Represent zero speed, spindle stops, dwells and rapid motion separately. Keep the feeds crate independent of CAM and stock storage. A CAM adapter maps StockView samples into borrowed bands and preserves station identity, stock ancestry, coordinate frame, resolution and uncertainty. Air requires positive evidence of clearance. A missing or ambiguous sample cannot justify a speedup. For unresolved contact report unknown even when other rings are resolved unless the unresolved contribution has a conservative bound.

A station belongs to a lowered move and an interval in path distance. Elapsed time changes with the schedule. Reuse contact by distance only while ordered geometry, cutter, stock snapshot and interpolation stay unchanged. Build contacts against the stock immediately before each cut, then advance stock in path order. Parallel evaluation of independent rate candidates is valid after those contacts are fixed. Multiple workers must see the same immutable snapshot and reduce ties deterministically. Invalidate the affected suffix after geometry, setup, tool or starting stock changes. If rate changes alter blending or the swept path, replay that geometry.

## Physical quantities and invariants

In the local frame, angle zero is forward travel. For straight lateral motion the first-order normal advance is `h(θ) = Fcenter/(n z) max(0, cos θ)`. Clip each interval to the leading half and split wraparound before integration. For a cylindrical band of height Δz and radius R, its contribution to removed area per unit path length is `Δz R Σ(sin β − sin α)` for disjoint leading intervals [α,β]. Integrate over actual bands, preserving axial gaps. Multiply by center feed and divide by 1000 for cm³/min. Compare this integral against independent swept-stock volume over the same travel. Curved or moving-axis contact needs the local velocity of the cutter surface relative to stock. Do not combine a contour correction with the same local velocity correction.

For R = 5 mm the intervals [60°,90°] and [−15°,15°] have equal angular span. Projected widths are 0.670 and 2.588 mm. Maximum chip fractions are 0.5 and 1. This example should fail any adapter that reduces a band to its total angle. Straight-wall contact must reproduce the existing closed forms, including the half-diameter transition and zero-lag one-sided peak.

For a first load estimate, apply the existing energy law to the in-contact mean and report the assumptions. For directional peaks integrate forces over active flutes at each phase with the axial helix offset, summing vectors and moments before taking extrema. Preserve the axial point of application. Derive mean spindle power from mean spindle torque and angular velocity. Check agreement with the area-based calculation in the constant-coefficient case. Keep edge force, radial coefficient, wear margin and calibration separate. A spindle power fit alone cannot identify all of them. Until measured coefficients are available, label scalar resultant and centroid estimates as such.

Return actual advance per tooth, in-contact mean and maximum thickness, MRR, mean torque and power, force and moment envelopes, deflection, stress, coverage and the basis of each estimate. Report numerical error or resolution where available. Finish scallop needs adjacent pass spacing and local surface geometry. It cannot be inferred from instantaneous immersion. Tool life comparisons require a common reference speed across candidates.

## Scheduling one path

1. Enumerate legal spindle range and RPM pairs for an uninterrupted run. Hold a manual range fixed. Choose a single RPM first. Use the same scaled power and torque limits at every station.
2. Solve for admissible center feed at each station. Preserve lower bounds such as chip thickness separately from upper bounds such as force, feed and torque. Use bisection only on intervals with a proven monotone constraint. Keep disconnected feasible sets when necessary. An empty set is a planning result with a location and cause.
3. Refine around entry, corners, contact changes, residual islands and re-entry. Bound the contact between stations or flag the interval as unverified. Samples alone cannot prove an absence of engagement spikes. Split blocks or hold a single conservative rate for the whole interval.
4. Reuse the forward/backward pass in [cycle_time/jerk.rs](../../crates/chipwise-feeds/src/cycle_time/jerk.rs). Expose entry, exit and attainable rates alongside durations. Brake before the limit. Under constant acceleration alone the minimum braking distance is (v₀² − v₁²)/(2a). Jerk limits can increase it. Include axis projections, curvature, controller block rate, interpolation tolerance, rotary motion and exact stops as the machine model supports them. The scalar timing estimator is insufficient for joint feasibility.
5. Minimize total predicted elapsed time over the fixed path. Include spindle transitions, entries, links and pass count when comparing different paths. Coalesce only if the replacement respects all local ceilings. Lower, post, replay rounded commands, and assess achieved rates with the same contact model. Report intervals where a chip floor is unattainable during acceleration or braking. Never raise feed through a hard ceiling to satisfy a floor.
6. Later, model spindle dynamics with time-indexed actual RPM, rate limits, settling and synchronization before allowing within-cut RPM changes. Online feedback would additionally require latency bounds, stale-sensor handling and defined authority over overrides.

## Failure handling and acceptance

**Correctness within the model.** A feasible claim covers the named constraints, motion assumptions and contact resolution only. Stale geometry, unsupported contact, nonfinite inputs and missing required checks cannot yield a verified schedule. Distinguish a search that exhausted candidates from a proof of infeasibility.

**Availability.** A failed optimization may return the unchanged original path with an explicit status and diagnostic. It cannot promote an unverified baseline to a verified result. Reuse a prior verified schedule only with the same input identity.

**Operational improvements.** Cache prepared models and ordered contact snapshots, batch numerical evaluations, and keep formatting and interprocess calls outside the station loop. Measure against the uncached evaluator before adding approximation or parallelism.

**Safeguards against misuse.** Preserve authored feeds unless the chosen policy allows replacement. Distinguish tap pitch, per-minute center feed and contour feed in the type system. Report chip-floor conflicts separately from machine overloads. Keep a move-level explanation of each rate change.

Start acceptance with a straight wall, inside corner, residual island, air gap, re-entry and short collinear blocks. Compare constant feed, constant chip and constrained look-ahead at equal RPM. Record time, peak load, volume error, length below chip floor, unverified distance, braking location and posted block count. Require convergence under sample refinement, invariance to splitting a straight block, and no new hard violations after post rounding. Verify controller traces and measured loads separately before relying on predicted margins on a machine.
