# Adaptive roughing acceptance: open edges (mold sample)

Status: proposed acceptance case for the new library's 3D adaptive (WP-22/25).
Source: diagnosis of the old chipwise-cam engine on main ad21a96, 2026-11-30.

## Why this case exists

Two defects in the old engine's roughing on `cam/samples/mold.step`. The new
adaptive must not reproduce either.

1. **Orbits on open walls.** With strategy Adaptive, the old engine roughs each
   level as a closed pocket (stock grown by the tool radius, minus the part
   shadow). It has no notion that the stock boundary is open to air. The
   vendored camlib `DiskFront` strategy then rides a guide and cuts full r/2
   orbits every ~0.7 mm. On the mold this produces 1,593 full circles around
   the ~1.7 mm outside band, at a single level (Z -12.76, full depth), although
   the requested stepdown was 4.12 mm. The upper levels (Z -4.92, -9.05) emit
   no moves at all, and a flat-finish pass clears the lowered left half.
2. **Slot-and-nub square wave.** With strategy Automatic (raster, economical
   routing), each raster stroke ends at the region boundary and links to the
   next stroke. The step wall is never followed, so it is left as a row of
   scallops/nubs (the simulator reports material left, e.g. 1.96 x 1.96 mm
   up to 0.57 mm thick near X 99.3 Y 14.7). Entering full-width slots into
   material then stepping over is also not adaptive engagement.

## Fixture

- Part: `cam/samples/mold.step`, 110 x 80 x 35 mm. Left half lowered 10 mm with
  a filleted dome boss; spherical recess and 8 degree drafted pocket on the right.
- Stock: 114 x 84 x 37 mm box (2 mm per side, 2 mm on top), the try-out app default.
- Setup: top, vise. Tool: 12 mm flat end mill. Wall allowance 0.3 mm, floor 0.2 mm.
- Engagement cap: 15% of diameter (1.8 mm radial), stepdown as computed by the
  feeds policy (4.12 mm in the current plan; the test should read it from the
  operation, not hard-code it).

## Definitions

- **Open edge:** a stretch of a level's clearing boundary that lies on or
  outside the stock boundary, so the tool can approach from air.
- **Orbit:** a closed or nearly closed loop (swept angle >= 300 degrees) of
  cutting moves whose radius is below the tool radius.
- **Engagement:** radial engagement computed against the in-process stock
  (stock-aware), not against the region boundary.

## Required (correctness)

1. **No orbits where the band is thin enough.** Where the stock left between an
   open edge and the part (plus allowance) is no wider than the engagement cap,
   the level is cleared by straight or contour passes entered from air. Zero
   orbits are allowed in the outside band of the mold.
2. **Approach from air on open edges.** Every level that has an open edge
   starts its cut outside the stock. No helix or plunge into material for that
   region. (Enclosed regions, such as the drafted pocket, may helix.)
3. **Engagement bound everywhere.** Stock-aware radial engagement never exceeds
   the cap, except documented entry exceptions (helix, first floor orbit in an
   enclosed region). In particular, no full-width slotting into material
   followed by stepover: that is what leaves the square-wave nubs.
4. **Walls are followed.** At each level the final pass along part walls
   (including the step between the lowered left half and the right half)
   follows the wall offset continuously. Material left by roughing at the
   wall is at most the wall allowance plus the scallop/tolerance budget.
   The simulator's "material left" check reports no regions outside the
   finishing allowance.
5. **Proper stepdown levels.** Levels are spaced at no more than the operation
   stepdown, from the first material depth down to the roughing floor. Every
   level that contains material emits cutting moves. No level is skipped and
   no level cuts deeper than one stepdown below the previous one. On the mold
   this means the lowered left half is roughed by the roughing operation, not
   left to a flat-finish pass.

## Desired (quality, not correctness)

- Outside-band passes run as one continuous loop per level, not segments.
- Links between regions retract only when a stay-down link would gouge or cross
  uncleared stock.
- Orbits/trochoids are used only where stock-aware engagement would otherwise
  exceed the cap (e.g. narrow enclosed slots), and the operation report says
  how many and why.

## Suggested checks

- Count orbits by scanning cutting arcs/polylines per level; assert zero
  within 8 mm of the stock boundary on the mold.
- Assert the set of cutting Z levels equals the planned schedule and that each
  is non-empty where the part shadow leaves material.
- Run the stock simulator; assert no material-left problems beyond the
  allowance and that peak radial engagement <= cap (with entry exceptions
  listed).
- Regression view: top-view plot per level (cut, link, rapid) saved as test
  artifacts, so a reviewer can see the shape at a glance.
