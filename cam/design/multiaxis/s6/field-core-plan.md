# Field-core rework: plan before any code

Status: a written plan, with no code yet. Base: `s6-morph` at `1073208f` (h2 plus harmonic and blended pocket guides, unmeasured). Decision requested: run the one-day spike in §6 and decide go or bail at the end of that day.

## 1. Why

The experimental adaptive (main `2272a9c2`, plus slice j in review) is a stack of case-specific planners:

- open fans with contact stretches and relief bends,
- slice j's open-strip raster,
- helix rings in closed pockets that switch to remaining-region offsets,
- notch handling,
- slot gaps.

Each new case has fixed one picture and broken another (slices e, f and g). Gardner has banned point solutions. The goal is one planner for open sides, pockets and notches.

## 2. The core, with its semantics

Per level and per connected component of uncleared, reachable stock:

1. **Domain D:** the legal tool-centre region (the centre domain from the section), intersected with the tool-centre positions that still touch stock: the Minkowski dilation of the remaining stock by R, minus air-only centres.
2. **Boundary data:**
   - u = 0 on the *source* part of ∂D: the cleared-region boundary, the open air edge for open sides, or the helix/entry footprint for closed pockets.
   - u = 1 on the *wall* part of ∂D: the centre-domain boundary from the part and protected stock.
   - Zero normal derivative elsewhere.
3. **Field:** solve Δu = 0 in D, which is Laplace's equation.
4. **Rings** are level sets u = c_k. They morph from the source shape to the wall shape by construction (Bieterman & Sandstrom 2003). Open sides and notches need no special case: their source is the air edge.
5. **Spacing by engagement, not by equal steps in the field.** The next level c_{k+1} is found by bisection on c so that the ring's engagement p95, measured against the *exact* cleared Clipper polygon, is at or under the aim. The hard limit is 1.25×. Where a ring locally exceeds that, it is split there and the remainder deferred to the next ring.
6. **Passes:** only the stock-removing stretches of each ring are cut (engagement above 0.25× the aim, with hysteresis), in climb direction.
   - Stretches less than 2 D apart are joined with stay-down travel through cleared area.
   - At open edges, passes are joined by loops in air past the edge (slice j's look).
7. **Last band:** the final ring is the wall offset (u = 1), under the last-band rule: take the band whole up to 1.25 stepovers, split it evenly between 1.25 and 2, and never leave a strip under R/4.
8. **Gaps:** stock the domain cannot reach, or can reach only above 1.25×, is left and reported (Fusion-style) with location and area, through the existing sidecar.
9. **Arrivals:** always find one, in the order stay-down, ramp, helix, then a stock-checked cleared-column plunge. The existing adapter code does this.

### Requirement classes

- **Correctness** (no gouge, no collision, climb, engagement at 1.25× or less): enforced by the existing adapter certificates and the prepared audit on posted motion. The core needs no per-chord certificate. The field only shapes rings, and engagement is measured exactly on polygons.
- **Availability:** always plan. Fall back to recording a gap, never to refusing the operation.
- **Quality:** few tiny motions and the slice j look on open sides. These are judged on workbench screenshots first.
- **Performance:** budgeted in §5.

## 3. Discretisation choice

| Option | For | Against |
|---|---|---|
| A. Finite differences on a raster (0.2–0.3 mm), with the S5 solver | The solver exists (S5 `wavefront/poisson.rs`, `plan/field.rs`), and `1073208f` already wraps it (`morph/field/solve.rs`, `contour.rs`). Marching squares gives the rings. | Rings need smoothing. Accuracy at sharp re-entrant corners is limited by the grid. |
| B. FEM on a triangulation of D | Exact boundaries, fewer unknowns. | A new mesher and solver, so more code and risk. |

**Recommendation: A.** Exactness comes from the engagement check on Clipper polygons, not from the field. The field only has to be smooth and monotone. The plan re-solves only when the uncleared region's topology changes (a component splits, an island clears, or a neck opens). Between re-solves, rings are further level sets of the same field, and the cleared polygon is updated incrementally by union with the swept disc of each pass.

## 4. What gets deleted, what stays

Deleted, about 2,700 lines at `2272a9c2` plus j and morph:

- the open-fan, contact-stretch and relief-bend code in `polygon_flow.rs` (most of its 1,347 lines),
- `polygon_flow/open_bay.rs` (139),
- slice j's `open_strip.rs`,
- `polygon_flow/pocket.rs` ring growth (496),
- `polygon_flow/closed.rs` (449),
- `closed/remainder.rs` (405),
- `closed/morph/blend.rs` (213).

Kept: the native adapter and prepared stream (`native*.rs`), the certification grid and domain checks, link choice and stock route, arrival and entry clearance, the helix, the gap sidecar, and the audit. New code is the core, estimated at 1,000–1,400 lines, reusing `morph/field*` (546 lines).

**Why this should not fail the way the S5 tracker's fields did.** The S5 Poisson and wall fronts needed a certified station and a swept-clear approach for every chord. Run 22L12 found that 0 of 2,279 mm² of wall-finisher area had a removal-free approach, and fallbacks took 84–99% of CPU. Here the planner certifies nothing per chord. The wall is reached as the final level set under the last-band rule, not as an approach problem. Engagement is measured on exact polygons, not on a raster. *Uncertain until the spike:* how level sets behave in thin necks and at strongly re-entrant corners, where field gradients bunch and pinch.

## 5. Plan-time budget

h2 Manifold takes 398 s end to end. Its profile is stock tile sweeps 15.7%, stock archive hashing 14.7%, archive material queries 12.0% and polygon booleans 11.5%, so most of the time is the stock and audit side, not ring geometry. The bail rule's target is Manifold at 20 s or less.

| Stage | Budget, Manifold, this box | Scaling |
|---|---:|---|
| Field solves (about 12 levels × 1–3 components × re-solves) | ≤ 2 s | Cells ∝ (area / h²). 30×30 mm at 0.25 mm is about 15k cells. A conjugate-gradient solve with ~100 iterations is about 10–50 ms. |
| Level-set extraction and smoothing | ≤ 1 s | ∝ rings × cells crossed |
| Engagement bisection | ≤ 4 s | Rings × ~6 evaluations × one Clipper offset and boolean (about 1 ms each). This is the one to watch. |
| Joining and links (existing chooser) | ≤ 2 s | ∝ passes |
| Prepared audit and stock replay (existing) | ≤ 10 s | Bracket's audit is 11.8 s today (run 60). **This needs work independent of the core.** |
| **Total** | **≤ 20 s** | |

The field core can meet its own share. The 20 s total also depends on the audit and stock path, which currently dominates. If the spike projects the geometry at 8 s or less but the total misses 20 s only because of the audit, that is a GO for the core plus a separate audit-speed task, not a bail.

## 6. One-day spike

The spike implements `LevelPlanner` on `s6-morph`, so the app chain and workbench screenshots work. It runs open sides, pockets and notches through the one core, with no special cases. Hours are approximate.

1. Hours 0–3: wire the core (field per component, rings by bisection, stretches, joining, last band) behind a setting.
2. Hours 3–5: run the originals' hardest levels (Bracket L0, Mold L11/L12, Manifold L0/L2/L5) and the hardest held-out variants (necks, notches, islands, tools of 6, 10 and 12 mm).
3. Hours 5–8: measure, project and take screenshots.

Per level it measures:

- field solve time against cell count,
- level-set extraction time against ring count,
- bisection calls per ring,
- cleared-polygon update time.

It then fits scaling curves and projects full Manifold planning plus audit, on this box and on one Mac-class core (by single-thread ratio from earlier receipts).

## 7. Go/no-go, fixed before the spike starts

**GO if** both hold:

- Projected Manifold total is 20 s or less, or there is a clear path to it with numbers for each stage.
- Workbench screenshots of the hard variants show no new clusters of tiny moves, with no refusals.

**BAIL if** either holds:

- The projection is over about 60 s with no identified algorithmic fix.
- The rings need per-geometry special cases to look right.

**Between those:** report the numbers, and the thread and Gardner decide. The decision is made at the end of the spike day, not after a build-out.

## 8. Stages after a GO

Each stage gates on workbench screenshots first (originals plus one random held-out variant per part), then full gates: audit, pinned camcheck or flow acceptance, strict post, and residue at or below land.

| Stage | Days |
|---|---:|
| S1: the core for all regions, special cases deleted | 2 |
| S2: joining, open-edge air loops, gaps, arrivals polish | 1 |
| S3: plan time (bisection caching, incremental cleared polygon, audit hot spots) | 1–2 |
| S4: land | 0.5 |

Total: about 4.5–5.5 days after the spike.

## 9. Bail branch: FreeCAD-style adaptive

FreeCAD's adaptive (libarea `Adaptive.cpp`) is LGPL-2.1. Options:

1. **Port it into our Rust workspace.** The ported module becomes LGPL. Users must be able to relink a modified version, which is awkward for a statically linked Rust binary. It would need the module kept as a separable dynamic library, plus legal review.
2. **Link the C++ library dynamically.** Licence-compatible, but it adds a C++/FFI build path to the Nix flake and the Mac build.
3. **Clean room (default unless Gardner decides otherwise).** Someone who has not read `Adaptive.cpp` implements it from a written specification derived from public descriptions and observed behaviour, using the reference harness in project files under `adaptive-vs-physcad/` (FreeCAD gets Bracket to 0.4 mm² residue in 1.9 s and the Mold level to 1.1 mm² in 6.4 s, single thread). Estimate: 4–6 days to the same gates, with uncertain parity.

## 10. Risks

- Level sets pinching in thin necks or at islands into small loops, giving tiny motions. Mitigation: a minimum loop length, then merge or defer. Unknown until the spike.
- Gradient bunching at re-entrant corners, giving rings too close together. Mitigation: engagement bisection with local splitting.
- Topology changes forcing many re-solves (Manifold islands). The plan-time risk is measured in the spike.
- Numerical robustness: a coarse grid, or a degenerate D such as a slot narrower than the tool, which becomes a reported gap.
- The audit dominating plan time regardless of the core (§5).
- Patents: level-set rings of a harmonic field are the published Bieterman & Sandstrom method (2003). No trochoids, circular peels or elliptic transitions. The VoluMill, Profit Milling and Delcam backfill constructions are not used.
