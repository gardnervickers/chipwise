# Stock sweeps for a tool that turns: what exists, what "follow the part" needs

Date: 2026-12-09. Status: reviewed by the stock-layer owner (M2), option C
accepted with the conditions below, then PAUSED the same day: Gardner chose
3+2 Roughing on Adaptive as the main path for roughing on the rotary. Scope: `chipwise-dexel` pose-move lowering only. The
verification replay (`stock/machine.rs`, `chipwise-sim`) is M1's.

## Why this matters

Rotary rough "around the axis" plans in seconds only while every cut is a
plain turn at one radius (bearing block: 3.3 s). That leaves sloped surfaces
in steps of up to a stepdown. Mature packages (Fusion Rotary Pocket) keep the
rotary turning while the tool follows the part. For us such a move turns the
tool and changes its distance from the rotary line at once, and the stock
model has no cheap sweep for it.

## Semantics and assumptions (unchanged)

- A `PoseMove` is a rigid tool whose tip moves on the straight chord between
  two tips while its axis follows the shortest arc. This is the contract of
  `stock/pose.rs` today and stays.
- A recorded sweep answers, for a Cartesian ray, with at most one run. The
  tile loop (`sweep_tiles`) and the sparse path depend on that.
- Concurrency and failure model: none new. Lowering is a pure function of the
  moves, the tool layers and the grid.

## Correctness requirements (from M2's review, restated)

1. A cutting layer's recorded sweeps never cover a point the cutter does not
   reach (no over-removal), up to nothing: this is a hard requirement.
2. A non-cutting layer's sweeps cover every point the layer reaches (no missed
   contact): hard requirement.
3. What a cutting layer fails to cover, and what a non-cutting layer covers in
   excess, is bounded by a stated slack tied to the grid pitch. Today the
   slack for turns is a quarter of the pitch (`TURN_SLACK_PITCHES`).
4. Dense and changed-ray replays agree bit for bit.

Everything below is a design choice inside those four.

## What exists

| Motion | Sweep | Error | Cost per move |
| --- | --- | --- | --- |
| Fixed axis | translation of each layer | exact | 1 sweep per layer |
| Any turning move | translation pieces with the mean axis | first order: a point at distance l from the tip is off by l·δ/2 per piece, so pieces are at most 0.5° and half a pitch of far-end travel | tens of sweeps per layer |
| Turn at one radius about a line the tool points through (new, 48b764fb) | wedge of a ring in two halves, end poses once per arc | exact below each layer's top; sliver rule above it | 2 sweeps per layer |

Measured: a piece costs about 0.5 ms of ray tests at a 0.17 mm pitch on a
46 mm bar. A ring move swept as a wedge costs a small fraction of that.

## The missing case

The tool turns by δ about the rotary line while its reach changes from r0 to
r1 (riding a flat, a lobe, a fillet). Facts that shape the choice:

- For a flat-ended cutter riding a planar face, contact is on the rim, and the
  floor of the swept volume is the face itself. In general the floor is traced
  by the bottom rim, not by the bottom face.
- The rigid motion between the two poses in the plane square to the rotary
  line is a rotation by δ about a pole. The pole lies r' = dr/dθ from the
  rotary line, square to the tool, so the tool's axis misses the pole by
  |r'|. On a flat 30° off square at 20 mm that is 11 mm, more than the
  cutter's radius: the "turn about a line the tool points through" model
  does not stretch to it.
- Replacing a move by the rotation about its pole changes any tool point's
  path by at most l·(1 − cos(δ/2)), second order in δ: 0.02 mm at l = 20 mm
  and δ = 5°. Translation pieces are first order. So one pole rotation can
  stand for a move that today takes 5 to 10 pieces.

## Options

**A. Shorter turns only (no kernel change).** Approximate a riding move by a
turn at the larger radius. Under-removal equals the radius change, so each
move may change radius by at most the slack (0.04 mm). On a flat that means
0.2° moves: tens of thousands of moves per ring, and the planning pipeline
pays about 0.1 ms of clearance per move. Rejected on cost.

**B. Convex hull of the two end poses of a layer.** Second-order accurate, one
run per ray (convex), no halves. But a ray against the hull of two cylinders
has no closed form; a support-function ray cast costs tens of support
evaluations per ray. Estimated to be no faster than pieces. Rejected unless
measurement says otherwise.

**C. Rotation about the pole, exact (recommended).** Sweep each cylindrical
layer as the rigid rotation by δ about the pole line. In a slice at position
x along the line the layer is a rectangle (height range by half-width
sqrt(R² − x²), off the pole by r'); its rotation sweeps the ring between the
circles through its nearest and farthest corners, cut off by the rectangle at
the first and last pose.
- Rays square to the line stay in one slice, so every bound is a circle about
  the pole or a straight edge of an end rectangle: closed form.
- Rays along the line cross slices at one (distance, angle) from the pole; the
  half-width at which the rectangle reaches that point solves a quadratic:
  closed form.
- A rotary line that is not along a grid axis falls back to pieces.
- Up to two runs per ray (through the ring's hole), handled with the same
  two-halves device as the plain turn.
- Requirement 1: the cutter layer is shrunk by the second-order bound before
  sweeping, so the recorded volume stays inside the true one. Requirement 2:
  non-cutting layers are grown by it. Requirement 3: a move is swept this way
  only when that bound is within the slack; otherwise pieces.
- The plain turn (pole on the rotary line, r' = 0) is the special case and
  keeps its simpler code.

Cost: about 400 lines in `sweep/turn.rs` plus the classification in
`stock/pose.rs`; no change to `sweep_tiles`, `planning/*` or `archive.rs`.
Tests: against translation pieces at a fine pitch on riding moves over a flat
and a lobe, for rays on all three axes; subset and superset checks on random
points; dense against sparse.

**D. Stay with level rings.** No further kernel work. "Around" keeps its
steps and stays out of the picker.

## Recommendation and open questions

Build C, behind the same slack rule as the plain turn. Open questions for M2:

1. Is shrinking the cutter by the second-order bound acceptable for
   requirement 1, given the bound is also charged against the slack?
2. Should the slack stay a quarter of the pitch, or come from the commit's
   tolerance budget (`CommitOptions::budget`), which `pose.rs` does not see
   today?
3. First-contact time inside such a sweep: fraction of the rotation at which
   the leading edge of the slice rectangle reaches the point. Same rule as
   the plain turn; any objection?

Uncertain: how many riding moves a ring needs once profiles come from
fixed-axis lines at 0.5 mm of arc; estimated 100 to 150 per turn, to be
measured before C is started in earnest.

## M2's review (2026-12-09) and where the work stopped

Option C is sound, with these conditions.

- Bound: the move and the rotation about its pole differ by a pure
  translation, so the bound is rho (1 - cos(delta/2)) with rho the tip's
  distance from the pole, not a tool point's distance from the tip.
- Preconditions, else pieces: both tool axes square to the line (the cross
  product of the two axes is along it), and no travel along the line.
- Never over-remove: erode the cutter by the bound in every direction
  (radius, and both caps), dilate non-cutting layers the same way, and check
  subset and superset on random points over the whole move.
- Slack: the commit budget's tessellation share (what stockview computes as
  `replay_share(.., ToleranceStage::Tessellation)`), plumbed into
  `pose::compile`; `min(share, quarter pitch)` is fine, a quarter pitch
  alone is not. The plain turn landed with a quarter pitch and should take
  the same slack when this is picked up.
- First contact: the plain-turn rule, kept in [0, 1] and monotone along the
  move; earlier contact on grown layers is fine.
- Sparse path: each sweep's box encloses its whole sector, one run per ray
  per sweep, and the dense-against-sparse test has rays on all three axes
  through the ring's hole.

Stopped at: `crates/chipwise-dexel/src/sweep/pole.rs`, a first draft of the
sweep (`PoleTurn`, `Beyond`, `pole()`) with its own tests. It is not a
module of the crate, so it has never been compiled. Not started: the
`Sweep` variant in `sweep.rs`, classification and erosion in
`stock/pose.rs`, the slack plumbing (`Settings` in `stock.rs`,
`planning.rs`, stockview `commit.rs`), and rings that follow the part in
`chipwise-ops-rotary/src/rough.rs` (profiles by linear interpolation
between the fixed-axis lines; rings currently stay at their level).

Known gaps in the draft: its hole test does not yet produce a ray with a
run on each side; the subset test should shrink by the bound plus about
0.01 mm so a 400-step sampling of the true move cannot miss a covered
point; a cutter the pole can lie under stops at its far face
(`Beyond::Stop`) and needs the same covered-or-within-slack rule as the
plain turn's sliver.
