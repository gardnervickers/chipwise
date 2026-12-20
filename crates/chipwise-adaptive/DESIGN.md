# Continuous adaptive clearing

[plan_continuous](src/continuous/mod.rs) plans one level in a physical
cutting plane. The caller supplies the legal tool-centre domain and the
removable material still present, both as even-odd rings in millimetres.
The caller must exclude centres that would touch protected material, even
when that material lies outside the requested cut. The shared CAM chain
owns the actual stock history, ramp motion, clearance checks and machine
constraints.

The level assumes a flat cutter of radius `R`, a fixed tool axis and climb
cutting with material on the right. A call owns its working data and plans
motions sequentially. Each move sees the material left by its predecessors.
Callers must supply the corresponding incoming stock when planning another
level that depends on those moves.

## Entry and guide widths

The [domain field](src/field.rs) records wall clearance on a coarse grid.
Each coarse cell spans four fine cells. The default fine pitch is `R / 128`.
The planning window extends around the material, so distant free space
need not fill the grid.

Entry grouping uses an opening at least as wide as the minimum round orbit
diameter, `R / 2`. This keeps independent entry candidates on opposite sides
of a thin neck. Once the components are labelled, the planner resets the
opening for [cutting guides](src/guide.rs) to the caller's
`min_clearing_width`, which defaults to zero. A front advancing from air
can therefore enter a strip too narrow to establish its own entry.

The helpers in [lib.rs](src/lib.rs) support caller decisions.
`min_clearing_width(radius)` suggests an explicit guide width.
`min_strip_room` adds grid-phase allowance to that width.
`min_helix_room` estimates the space needed for a round orbit at the
default pitch. Actual entry still requires a fitting loop. The planner
tries a round orbit or a racetrack and checks its chords. A round orbit
keeps its source circle when the entire centre disc fits inside the domain
with the wall margin and the caller's entry error allowance. A racetrack
always follows its checked lines.

[plan_with_entry_error](src/continuous/mod.rs) reserves a maximum lateral
deviation `e` for a circular entry's linearization and rounding. It credits
only the floor lap of the checked chords with a cutter of radius `R − e`.
For an orbit radius `r ≤ R − e`, every point in that sweep lies in the
disc of radius `R + r − e` cleared by a complete circular lap within the
allowance. A return or loaded cut can therefore rely on that removal with
either entry. The raster can retain a thin fringe of extra stock. The
adapter offers the actual descent and lap to the shared judge and retries
the checked chords on refusal. The judge owns the accepted stock history.

Long chambers can require repeated one-way strokes across the full width
once an expanding spiral meets a wall. When two equally roomy centres in
the same component have a wide corridor between them, the planner can open
a second round core at the far end. It waits for the first open front and
requires solid stock around the new opening at that time. The extra lift
and ramp trade against fewer returns. The level has no vertical timing
model, so the net saving depends on the host's entry and transfer costs.

## Cutting and returning

Distance contours orient the front. For each directed cutting chord with
unit direction `u` from `a`, [the sweep](src/bitmap/sweep.rs) measures each
newly swept cell centre `p` at radial coordinate `R + cross(u, p - a)`.
Zero is the rightmost rim and `R` is the centreline. The largest coordinate
must stay within `min(requested_width, R)`. [The march](src/continuous/advance.rs)
can shorten a bite or roll off before a wall. Entry orbits are separate
from the cutting width bound.

[Local joins](src/continuous/join.rs) and
[longer crossings](src/continuous/join/bridge.rs) include the incoming
direction and the next loaded stroke. A return can replace the beginning
of a cut only if it covers the material that the displaced prefix would
have cleared. The host prices the whole proposal via `TransitCost`. Its
half-open range names legs at link feed, where leg `i` connects points
`i` and `i + 1`. Only a clear middle section can travel at link feed.
The search may require a lift.

A [reversible trial](src/bitmap/trial.rs) applies candidate sweeps in
order and restores the changed window on rejection. The selected motion
is replayed before committing its stock changes. An approach cannot use
clearance created by a later cut.

## Results and limits

The result contains ordered cuts, entries, stay-down links and lifts.
`target_area` and `left_area` count represented material before and after
the emitted sweeps. Unreachable stock and material left by a bounded
search remain in the residual. `load` records each engaged cutting chord's
maximum radial coordinate divided by the effective width. Finite pitch
limits this evidence to the sampled stock. Independent verification of
machine motion remains necessary.

Cancellation, an oversized grid, exhaustion of the pass budget or a
failed sweep check returns an error and discards the partial level.
An empty level or one without a usable entry may succeed with no motion.

## Reproduction

Use `adaptive-drv LEVEL.txt --continuous` for a single level. The explicit
flag prevents a historical unlabelled benchmark from running a different
planner. The driver uses fixed feed rates for comparison. Its JSON timings
do not include the shared CAM chain.

See the [proposal](../../docs/research/2026-12-15-continuous-roughing.md),
[connected feature comparison](../../docs/research/roughing-breadth/README.md)
and [independent replay](../../docs/research/continuous-eval/README.md) for
coverage, timings and known limits.
