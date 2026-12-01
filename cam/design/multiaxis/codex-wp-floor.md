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

### Acceptance coupons

The filleted annular pocket uses a 2.5 mm bull-nose cutter with an island.
The stepped annular pocket uses a 1.8 mm flat cutter on two levels. Camcheck
owns both fixtures, independently authored stock preparation and reference
paths, and the mutation gates. The prismatic acceptance test replaces the
reference finish with a planned path and uses the same verification gates.
The stock preparation leaves 0.40 mm of axial skin.

| Coupon | Generated plan at 1 / 4 Rayon threads | Fast generated L3 and LinuxCNC L4 |
| --- | ---: | --- |
| Filleted island, parallel | 1.674 / 1.548 s | 0 mm gouge and scoped leftover, 0 collisions and stock rapid hits |
| Two levels, inside-out offset | 0.375 / 0.250 s | 0 mm gouge and scoped leftover, 0 collisions and stock rapid hits |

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
test also passes the opt-in 5 s per-operation budget.

| Sample | Setup and operation | Plan time |
| --- | --- | ---: |
| Bracket | Top face Z-1 | 51 ms |
| Bracket | Floor Z-11 | 270 ms |
| Bracket | Open pocket floor Z-11 | 89 ms |
| Bracket | Floor Z-18 | 294 ms |
| Manifold | Top setup, top face Z-1 | 56 ms |
| Manifold | Top setup, floor Z-7 | 149 ms |
| Manifold | Top setup, floor Z-16 | 101 ms |
| Manifold | Top setup, floor Z-23 | 405 ms |
| Manifold | Bottom setup, top face Z-1 | 53 ms |
| Manifold | Bottom setup, floor Z-9 | 129 ms |
| Mold | Top face Z-1 | 49 ms |
| Mold | Floor Z-5 | 75 ms |
| Mold | Floor Z-11 | 763 ms |
| Mold | Floor Z-13 | 81 ms |

### Fresh sample imports and posting

The HTTP test imports each sample with its default stock and operation list.
The LinuxCNC post preview includes spindle speeds for generated floor
sections. The table uses timings from one import-and-plan run. The post test
waits for current-revision verification before checking export blockers.

| Sample | Floor outcomes on default stock | Import and plan | Remaining full-export blockers |
| --- | --- | ---: | --- |
| Bracket | All 4 generated | 9.15 s | Stock roughing, shoulder walls, 6 mm slot, spot drills, holes, tap, and counterbore |
| Manifold | All 6 generated | 14.74 s | Stock roughing, shoulder/island/pocket walls, spot drills, holes, and tap |
| Mold | All 4 generated | 56.81 s | Stock roughing, entry refusals on parallel surface, waterline walls, and rest shallow contours |

On fresh stock the four Bracket floors planned in 56–682 ms each and the six
Manifold floors in 122–400 ms each. Mold's Z-1, Z-5, Z-11, and Z-13 floors took
34, 48, 591, and 64 ms. Mold's existing cross-finish took 31.44 s. Its
parallel surface and waterline refusals reported 10 and 2.2 mm of stock
above their entry tips, respectively. Rest finishing also lacked a clear
approach.

### Limits

Floor finishing requires an aligned fixed axis and a flat or bull-nose
end mill with a flat bottom. Open edges use the selected face projection
as the tool-centre limit. Walls on a closed part are represented by the
above-floor cap or overhang projection. The full cutter and assembly still
go through the shared collision checks.

Ramp candidates follow the checked cut curves and use the incoming stock
enclosure to choose a safe starting height. Long ramps and confined
withdrawals may require an earlier roughing operation. WP-22 supplies that
operation independently. The stock and post results here are from simulated
replay.
