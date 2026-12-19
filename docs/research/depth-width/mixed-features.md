# Scope Adaptive operations on the mixed mold

The 110 × 80 × 35 mm [sample mold](../../../cam/samples/mold.step) has a
drafted rectangular pocket, a spherical recess, and a domed region.
Use one Adaptive Wavefront operation per group that needs different cut
parameters or traversal. Keep the operations in one +Z setup so each
reads the stock left by its predecessors.

## Workbench workflow

1. Add **Adaptive Wavefront** for the surrounding material. Leave the
   machining target at the setup model. In **Stay off**, select the complete
   drafted pocket's floor, walls and blends. A picked face set protects
   its projected footprint at every cutting depth, with cutter-radius
   clearance. This keeps the exterior stock eligible and leaves the cavity
   for a separate operation. Inspect the saved face set. Picking only the
   floor would protect the narrower floor footprint and could let this
   operation cut the upper draft.
2. Add another **Adaptive Wavefront** after it. In the geometry selector,
   add the closed chain around the drafted pocket's **upper rim**. Leave
   **Stock contours** empty in this operation. The rim acts as a machining
   boundary, so a 6 mm cutter with the default tool-inside containment
   stays inside that projected loop in ordinary clearing. The target
   shape, live stock, chosen tool and allowances still determine the
   sections at each level. Assign the second operation's cutting settings
   independently. With the traversal setting available, use **Passes →
   Roughing order** in each operation.
3. Select a **Bottom height** when the operation must stop at a particular
   setup level. Bottom sets the planner's depth limit before applicable
   floor allowance. A qualifying floor pick or its complete trimming
   loops can establish the floor as well as a footprint. An upper rim
   generally establishes XY scope only. Adaptive does not expose a **Top
   height** cut limit. Clearance, retract and feed heights govern motion
   above/into the cut, and the planner still reads the true incoming stock.

If the surrounding scope should stop at an existing STEP outline, another
workflow is to pick the outer outline under **Stock contours** and the
pocket's upper rim as an ordinary closed chain. The operation processes
the area inside the outer loop and outside the inner loop. The loop is
a projected machining-area limit. The real blank remains the source of
material and checks. For this mold the top deck outline excludes the
entire 2 mm stock band beyond the part's nominal XY bounds. Outward
Additional offset expands the outer loop **and contracts the exclusion
around the pocket** because the planner offsets the already-subtracted
region. It cannot independently extend the outer boundary while preserving
the pocket exclusion. Use Stay off with the setup model when the exterior
band is in scope. The closed-chain **Tool containment** options move the
footprint boundary before the cut. Center lets the cutter centre reach
the selected edge. Outside adds a diameter, wall allowance and minimum
clearing room. The separate **Setup XY limits** rectangle limits cutter
centres. These fields scope cutting, and travel still undergoes stock
and clearance checks.

**Outside entry only** governs entry, withholding a helix where its sweep
would meet stock. It cannot serve as an exterior-only machining mask. A
cavity can become reachable from a proven cleared approach. Conversely
a cavity that needs a fresh helix can remain uncut. Keep explicit scopes
for the cavities that must receive independent work. Projected geometry
also cannot distinguish features that overlap in XY and need different
cuts at the same depths. A lower bound suffices for some stacked-feature
cases. Arbitrary volumetric selection or a global machine-cavities
toggle would be additional functionality.

## Mold evidence

The [driver](mixed_features.rs) imported the sample with the standard
mesh settings and planned two Adaptive operations on a
114 × 84 × 37 mm box with workholding set to None and the bundled 6 mm
flat end mill. Simulation and post used normal Engine entry points.
The 2 mm side margin and 1 mm top and bottom margins define one blank
for both operations. Face 3 supplied the outer deck loop, and the
rectangular pocket chain is the deck's separate eight-edge opening in
the +X/−Y quadrant. The Stay off case uses the 17 faces of the drafted pocket from
the inspection report at `955fd066a:cam/samples/insight/mold.report.txt`.

On NixOS at `955fd066a`, the planner's measured stock at the operation
boundary and the final posted replay gave the following results.
Snapshot recording was enabled for inspection only.

| Surrounding selection | Plan after first operation | Final posted replay | Total stock remaining in replay |
| --- | --- | --- | ---: |
| Deck outline minus pocket rim | Sphere cleared, pocket, exterior and dome witnesses still occupied | Pocket and sphere cleared, exterior and dome witnesses still occupied | 347,475 mm³ |
| Setup model with Stay off around drafted pocket | Sphere, exterior and dome witnesses cleared, pocket witness still occupied | All four witnesses cleared | 295,528 mm³ |
| Stay off plus Outside entry only | Exterior and dome witnesses cleared, pocket and sphere witnesses still occupied | Sphere witness still occupied | 297,629 mm³ |

Witnesses are in part coordinates. The drafted pocket is sampled at
`[30, -22, 30]`, the spherical recess at `[25, 10, 33]`, the
outer band at `[56, 0, 30]`, and the domed region at
`[-43, 0, 33]`. Each witness began occupied. Both operations were
present in each posted program, with complete replay and zero sampled
gouges and collisions. The minimum pocket cutter-tip height was Z23.2,
consistent with a 0.2 mm allowance on the nominal floor at Z23. The
checks establish scope and stock order at the four witnesses.

The difference in total remaining stock was 51,947 mm³. It includes the
domed region and other stock within the deck as well as the exterior band.
On a 0.5 mm midpoint grid, the contour-first replay retained all
28,712 mm³ of the band outside the nominal XY bounds. The Stay off
workflow retained 18,624 mm³ in the same band and left less stock at
other heights and locations as well. The band measurement spans the
full blank height. The Stay off operation's lowest sampled cut-tip
height was Z23.16. Exterior work below that depth needs an explicit
depth limit and verification. Outside entry only retained the same
18,624 mm³ in the exterior band and added 2,100 mm³ of total remaining
stock. The spherical witness stayed occupied, while the domed-area
witness was cleared. This entry restriction leaves other cavities to
be scoped explicitly according to the desired machining order.

At `378d55736`, the NixOS check ran the
Stay off operation with `levelFirst` and the rim operation with
`depthFirst`. Posted stock at the exact start of the second operation
agreed with the planning snapshot at all four witnesses. The mixed
request also produced the same program identity, cut counts and
remaining volume as the baseline Stay off workflow. It exercised
per-operation settings and fallback. The first interval could not
qualify the core, and the second could not establish coverage at the
required levels. Both rolled back. The first operation ended at 1,389.9 s
and the complete posted program at 4,438.7 s. This is a scope test.
Its boundary and depth differ from a whole-part job.

## Reproduce

On a checkout with the traversal setting, set `CW_POCKET_TRAVERSAL` to
`levelFirst`, `depthFirst` or `compare` to apply that choice to the
pocket while the surrounding operation uses `levelFirst`. On the
baseline leave this variable unset. The driver uses native job authoring.

```sh
cp docs/research/depth-width/mixed_features.rs crates/chipwise/tests/mixed_features_scope.rs
CW_SCOPE=contours RAYON_NUM_THREADS=2 nix develop -c cargo test --profile quick -p chipwise --test mixed_features_scope -- --nocapture
CW_SCOPE=avoid CW_POCKET_TRAVERSAL=depthFirst RAYON_NUM_THREADS=2 nix develop -c cargo test --profile quick -p chipwise --test mixed_features_scope -- --nocapture
CW_SCOPE=avoid-outside-entry RAYON_NUM_THREADS=2 nix develop -c cargo test --profile quick -p chipwise --test mixed_features_scope -- --nocapture
```

Validation was limited to planning, simulation and post evaluation.
