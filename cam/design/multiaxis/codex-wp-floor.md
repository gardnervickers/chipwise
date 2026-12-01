# Flat-area and floor finishing

## Status

Implemented in `chipwise_ops_prismatic::floor` and registered under
`flat_finish` in `NextRegistry::production` on base `d858fa52`. The draft and
target resolver normalize `flatFinish`, `floor_finish`, and `finish` to that kind. Bracket,
Manifold, and Mold all get their default floors from the same operation
geometry builder. The legacy generated `floor_z` is 0.02 mm below each
surface. Planning uses setup-local heights from the selected mesh faces.

### API and planning

- `FloorFinish::new(FloorOptions)` takes stepover, independent axial and
  radial allowances, an offset or parallel pattern, cut direction, and an
  optional setup-local Z for automatic horizontal-face detection.
- Use a planar chart with a fixed, aligned tool axis and a nominal part
  clearance scene. Target IDs, containment, and avoids use the standard
  `Selection` attachment. The app resolves the tool and feeds through the
  existing calculation path and puts a clockwise spindle event first.
- Each floor uses the union of its projected triangles. The pattern subtracts
  the clearance-offset shadow of the part above the programmed tip. Open
  edges remain accessible. Flat cutters use their full radius. Bull-nose
  cutters use the circular corner profile, with conservative radial bands
  bounded by half the contact tolerance share. The shared pipeline checks
  the fixed-depth curves against the actual assembly, part, and fixtures.
- Finish upper floors first. Run the floor fill before the wall and island
  loops at each level. Offset order may go inside out or outside in. Parallel
  travel may go one way or alternate.
- The standard linker checks an axial approach through air first, then tests
  a 3° straight or contour-following ramp within the checked cut geometry.
  Stock checks use the incoming snapshot throughout. Material removal can
  open additional links that this conservative mode will decline. A refused
  entry reports the opening or tool-clearance problem.
- The floor opts into the linker's finishing-stock check for cutting spans
  and cutting approaches. It sweeps the flat portion of the tool for stock
  above the finishing stepdown plus planning tolerance. A peripheral band
  one stepover plus tolerance wide, capped at half the flat radius, is
  checked for radial engagement. An inconclusive axial sweep refuses the
  operation.
- The app models a 0.20 mm removable skin. The finishing stepdown limit
  defaults to the calculated value and can be set up to 0.60 mm. A full-width
  opening track is allowed in the thinner of the modeled skin and the
  finishing stepdown, plus tolerance. Above that skin, sampled radial
  immersion on the cylindrical flank is limited to the programmed stepover
  plus tolerance. On bull-nose corner rings, this limit applies when at
  least 135° of the leading circumference is engaged. Floor and wall
  allowances specify stock left for a later operation.
- Floor finishing also checks every cutting span against the incoming stock.
  The effective finishing stepdown plus planning tolerance bounds material
  standing above the tool tip. The modeled axial skin is 0.20 mm, reduced
  when the operator selects a smaller stepdown. Across the tool width, only
  this skin plus planning tolerance may remain. Above it, the check samples
  radial immersion along the span and refuses widths over the finishing
  stepover plus planning tolerance. The programmed floor allowance sets the
  stock thickness to leave on the part.

### Acceptance coupons

The filleted annular pocket uses a 2.5 mm bull-nose cutter with an island.
The stepped annular pocket uses a 1.8 mm flat cutter on two levels. Camcheck
owns both fixtures, independently authored stock preparation and reference
paths, and the mutation gates. The prismatic acceptance test replaces the
reference finish with a planned path and uses the same verification gates.
The stock preparation leaves 0.40 mm of axial skin. The coupon check allows
0.50 mm before planning tolerance to accommodate that skin within the
0.10 mm planning grid.

| Coupon | Generated plan at 1 / 4 Rayon threads | Fast generated L3 and LinuxCNC L4 |
| --- | ---: | --- |
| Filleted island, parallel | 4.096 / 4.455 s | 0 mm gouge and scoped leftover, 0 collisions and stock rapid hits |
| Two levels, inside-out offset | 1.988 / 2.042 s | 0 mm gouge and scoped leftover, 0 collisions and stock rapid hits |

Generated full-tier L3 replay measured the same zero results at 0.08 mm.
The fast L3 and L4 tests use a 0.18 mm verification grid. The planning tests
compare canonical paths at 1 and 4 Rayon threads, check that the roughed skin
uses ramps, and check upper-before-lower cutting order. Set `CHIPWISE_ENFORCE_PLAN_BUDGET=1` to
enforce the 5 s per-coupon planning budget. Timings print with `--nocapture`.

The independent fast and full baselines both measured 0 mm gouge and zero
collisions and stock rapid hits. Their scoped leftovers at fast and full
resolution were 0 and 0 mm on the filleted floor, 0 and 0.016176 mm on the
upper step, and 0.010 and 0 mm on the lower step. Full-tier stock replay
detected 0.237219 mm of gouge with the bull corner removed, 0.348529 mm of
leftover with excess radial allowance, 0.351471 mm of leftover with the lower
floor skipped, and 0.380882 mm of gouge with an incorrect cutting depth.

### Default jobs on pre-cleared test stock

The app test runs every default floor through the production operation
planner with the original STEP part and fixtures and an idealized dexel
snapshot cleared to below the floor. Every planned path has a positive
spindle event before motion, an axial approach verified against the incoming
stock, and cutting motion. An automatic cutter diameter limit uses the
narrowest selected span or a known channel width where available. The app
test also passes the opt-in 5 s per-operation budget. Times are from one
budgeted test run.

| Sample | Setup and operation | Plan time |
| --- | --- | ---: |
| Bracket | Top face Z-1 | 157 ms |
| Bracket | Floor Z-11 | 790 ms |
| Bracket | Open pocket floor Z-11 | 215 ms |
| Bracket | Floor Z-18 | 1,677 ms |
| Manifold | Top setup, top face Z-1 | 148 ms |
| Manifold | Top setup, floor Z-7 | 607 ms |
| Manifold | Top setup, floor Z-16 | 607 ms |
| Manifold | Top setup, floor Z-23 | 1,725 ms |
| Manifold | Bottom setup, top face Z-1 | 153 ms |
| Manifold | Bottom setup, floor Z-9 | 367 ms |
| Mold | Top face Z-1 | 232 ms |
| Mold | Floor Z-5 | 261 ms |
| Mold | Floor Z-11 | 1,604 ms |
| Mold | Floor Z-13 | 446 ms |

### Fresh sample imports and posting

The HTTP test imports each sample with its default stock and operation list.
**Face stock** clears the Z−1 skin before floor finishing. **Rough stock**
has no strategy and leaves the deeper floors buried. Each floor refusal
reports the standing material in millimetres and the setup coordinates, and
directs the machinist to rough the area first. The LinuxCNC post preview
omits the refused floors and lists each refusal as a blocker that must be
resolved before export.

| Sample | Floor outcomes on default stock | Standing stock above the affected floors |
| --- | --- | --- |
| Bracket | 1 top face generated, 3 deeper floors refused | 10.01, 10.01, and 17.01 mm |
| Manifold | 2 top faces generated, 4 deeper floors refused | Top setup 6.01, 15.01, and 22.01 mm. Bottom setup 8.01 mm |
| Mold | 1 top face generated, 3 deeper floors refused | 4.01, 10.01, and 12.01 mm |

An untouched 1 mm top skin exceeds the samples' 0.30 mm axial finishing
limit. The top-face floor paths in the table pass on the stock left by facing.

### Limits

Floor finishing requires an aligned fixed axis and a flat or bull-nose
end mill with a flat bottom. Open edges use the selected face projection
as the tool-centre limit. Walls on a closed part are represented by the
above-floor cap or overhang projection. The full cutter and assembly still
go through the shared collision checks.

Ramp candidates follow the checked cut curves and use the incoming stock
enclosure to choose a safe starting height. Long ramps and confined
withdrawals may require an earlier roughing operation. WP-22 supplies that
operation independently. The radial check samples axial bands at 0.10 mm
or finer and motion at intervals of 0.50 mm or less. It can miss engagements
between samples. The stock and post results here are from simulated replay.
