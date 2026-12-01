# WP-23b brief: tapped-hole recognition, tapping and thread milling

Read `codex-wp23.md` (whole file, including Status and Upstream gaps) first.
This package continues it on branch `wp23-taps`, based on `wp23-holes`.

## Goal

The bracket and manifold samples model their M5 and M8 threads at the pilot
(tap drill) diameter, with or without STEP thread or cosmetic-thread data.
Pass 1 refused to tap them and tapped separately modelled Ø6 bores instead.
Make the app recognise these as tapped holes, drill the tap drill, and tap
them to the thread, with thread milling as an alternative.

## Requirements

1. **Recognition.** `chipwise-part-insight` already has `HoleGroup.
   thread_guess` (`ThreadGuess`, `ThreadBasis::{TapDrillDiameter,
   NominalMajorDiameter, AuthoredThread}`). Check what it produces on the
   samples. Use, in order: authored STEP thread data (AP242 / cosmetic
   thread, thread attributes on faces or PMI, if the importer can reach
   them; report what the sample STEP files actually contain), then a pilot
   diameter that matches a standard metric coarse/fine (and UNC/UNF) tap
   drill within tolerance, then a nominal major diameter. Carry
   designation, pitch, major diameter, thread depth and confidence to the
   hole targets in `chipwise-cam`. Fix gaps in part-insight in its own
   files; keep the standard tap drill table in one place.
2. **Tapping the recognised holes.** The tapping adapter uses the thread's
   major envelope, not the modelled pilot wall, to decide what the tap may
   cut: a recognised tapped hole permits removal out to the major diameter
   along the thread depth (a finite thread envelope), so contact, stock
   commit and posted deviation measurement do not report gouge for the
   thread. Do this as the smallest shared mechanism (for example a per-hole
   permitted-removal cylinder in the selection or contact scene) and list it
   under shared-crate changes. Pitch comes from the thread; tool pitch must
   match or the op refuses with a typed error. Drill depth for the pilot
   covers the thread depth plus tap lead.
3. **Thread milling.** Add `thread_mill` as a strategy for recognised
   threads: helical interpolation at the thread pitch (internal, right
   hand default, climb), single-point or multi-form tool per the tool
   library's thread mill definition, radial passes per the operation, arc
   lead in and out, top-down or bottom-up. Helices go through the existing
   camcore helix passes and post as G2/G3 with Z. Register it in
   `NextRegistry::production()` for the existing `thread_mill` kind.
4. **Samples.** Change the sample default jobs so M5 and M8 holes are
   spotted, drilled to tap drill and tapped (or thread milled when the
   job selects it); drop the Ø6-bore tapping stand-in if it is no longer
   needed. End-to-end sample test as in WP-23: valid toolpath, posted
   G33.1/G84 (tap) or helical G2/G3 (thread mill), simulated hole at the
   major diameter over the thread depth within tolerance, zero gouge and
   collisions, cold plan time per operation under 1 s.
5. **Coupons and mutations.** Coupon with an M6 tap-drill hole: recognised
   as M6x1; tap and thread-mill paths. Mutations: wrong pitch (refused or
   caught by pitch check), thread mill helix not compensated for tool radius
   (diameter gate), thread envelope missing (gouge reported on tap).

## Process

As in `codex-wp23.md`: worktree here, branch `wp23-taps`, `robo-git
commit` in reviewable steps, `CARGO_BUILD_JOBS=8`, `CARGO_TARGET_DIR=$PWD/target`,
focused tests and `scripts/check.sh --fast` (another check may be running;
that is fine). Do not push. Append `## Status` and `## Upstream gaps`.

## Status

Both sample STEP files use AP214. They contain cylindrical pilot walls and
have no authored thread annotations. Recognition inferred M5×0.8 from the
bracket’s three Ø4.2 mm pilots and M8×1.25 from the manifold’s four Ø6.8 mm
pilots. The modeled pilot depths are 12 and 20 mm. The planned full thread
depths are 9.5 and 16 mm, respectively. For blind holes with inferred depth,
recognition reserves three pitches for the tap lead, drill point, and
bottom clearance, then rounds down to the nearest half millimetre.

Part Insight reads face-anchored STEP thread intent before consulting its
metric and Unified cut-tap tables. CAM targets preserve the designation,
pitch, major diameter, thread depth, basis, and confidence. Diameter-only
inferences are selectable. The sample defaults select their documented M5
and M8 patterns for threading and retain the plain bores as plain geometry.
A new job chooses rigid tapping when the machine enables synchronization
and thread milling otherwise. Saved jobs retain their generated operation
kind. The Workbench offers the thread-mill mode when the catalog has a
compatible cutter.

The tap planner checks the programmed pitch against the tool and verifies
that the committed pilot clears the thread depth plus tap lead. Its
default R level is 1 mm above local stock support to leave clearance over
the spot taper. The thread-mill planner verifies the pilot, offsets the
orbit by the cutter radius, and preserves thread pitch through the arc and
helix pipeline.
It supports single-point and fixed-pitch multi-form cutters, radial and
spring passes, both axial directions, and tangent arc leads. The default
right-hand path climbs bottom-up with a clockwise spindle. The reference
catalog has separate long-reach M5 tools for the bracket shoulder.

### Shared-crate changes

- `chipwise-geom` carries validated finite removal cylinders in the same
  operation-scoped `RemovalVolumes` used for chamfer permissions. The gate
  supplies those volumes to contact, and the operation cache fingerprints
  and persists them with the path.
- `chipwise-contact` also certifies exterior columns against the original
  part mesh to reuse non-cutting clearance on repeated thread moves.
  Fixture and stock collision checks still use their physical geometry.
- `chipwise-cutter` adapts a necked thread mill to the existing cylindrical
  slot-cutter envelope so the upper face of the cutting head is classified
  with the cutting edges. Camcheck uses the same assembly mapping.
- `chipwise-camcore` reports a typed pitch mismatch and checks the curved
  non-cutting sweep in a Cartesian cylinder before resorting to the stock
  mesh. The linker omits shifts between radial passes when their centres
  already agree within canonical continuity tolerance. The normal post
  and decoder carry the cycles and helices.
- `chipwise-sim` and `chipwise-camcheck` apply a permission to deviation
  samples attributed to the owning operation, including independent posted
  replay. The app persists the permissions with its paths. Stock commit
  removes the actual cutter swept volume from the checked path. Native
  replay uses the catalog major diameter when a tap has no explicit
  replay diameter.

### Coupon verification

The M6×1 coupon uses a modeled Ø5 mm pilot. The posted tap and single-point
mill each measured 0.026549 mm maximum major-diameter error and
0.021429 mm thread-depth error against 0.18 mm limits. Both had zero gouge,
collisions, and rapids through stock. The LinuxCNC post retained G33.1 for
tapping and helical G3 with Z for milling. The multi-form case verifies one
pitch of axial travel and checks both hands in both axial directions.

| Mutation | Expected check |
| --- | --- |
| Tap pitch changed from 1 mm to 1.25 mm | Typed `ThreadPitchMismatch` |
| Pilot reaches the thread but stops short of the tap lead | Pilot depth refusal |
| Omit the thread-mill orbit radius compensation | Major-diameter gate |
| Remove the tap's finite envelope | Planning refusal and posted gouge gate |

### STEP sample verification

The two production sample tests validated canonical paths, independently
decoded and replayed LinuxCNC output, and built setup sheets. They checked
the major diameter at 20%, 50%, and 80% of the thread depth and measured
the remaining pilot below the thread at the tap lead. All threaded
regions measured zero diameter error, depth error, and gouge at 0.25 mm
replay spacing. The sample programs had no collisions or rapids through
stock. Mold planned zero holes.

| Sample | Strategy | Thread plan (ms) | Slowest operation (ms) | Thread blocks |
| --- | --- | ---: | ---: | --- |
| Bracket | Tap | 36.786 | 738.153 | 3 G33.1 |
| Manifold | Tap | 286.353 | 317.955 | 4 G33.1 |
| Bracket | Thread mill | 253.803 | 584.152 | 42 G2/G3 with Z |
| Manifold | Thread mill | 104.118 | 470.665 | 60 G2/G3 with Z |

Cold operation times use a fresh planning cache and the 0.10 mm job
tolerance. The 1,000 ms limit excludes STEP analysis, previous stock
settles, posting, and replay. Tests report the timing on every run and
enforce the limit when `CHIPWISE_ENFORCE_PLAN_BUDGET=1`. The tapped-hole jobs
also ran the ordinary hole operations. Their full-job gouge maxima were
0.024524 mm for the bracket and 0.006419 mm for the manifold. The thread-mill
jobs ran just the spot, pilot, and thread-mill groups. Their full-job maxima
were 0 and 0.006419 mm, respectively. These values passed the standard
tolerance gate. The per-thread-operation gauge separately required an exact
zero.

The metrics files are `cam/acceptance/metrics/holes/workbench-samples.json`
and `cam/acceptance/metrics/holes/workbench-thread-mill-samples.json`. Set
`CHIPWISE_HOLES_SAMPLE_OUT` to save the jobs and Workbench drafts.

```sh
CHIPWISE_HOLES_SAMPLE_OUT=/tmp/chipwise-wp23-taps RAYON_NUM_THREADS=4 \
  CARGO_BUILD_JOBS=8 CARGO_TARGET_DIR="$PWD/target" nix develop -c \
  cargo test --locked --profile ci -p chipwise-cam --lib \
  engine::holes::tests::production_ -- --ignored --nocapture --test-threads=1
```

### Project checks

The 11 focused hole tests, six cutter mapping tests, and 16 Part Insight
unit and sample tests passed. The original cold pocket-floor hole gate
measured 36.598 ms against its 50 ms limit in the focused run. The
Workbench passed all 16 API tests and 36 JavaScript tests. The manifold
cache regression checked seven canonical paths, including the thread mill,
and verified restart reuse and regeneration of a corrupted entry.

`scripts/check.sh --fast` passed the changed-file formatting and layering
checks, 1,085 Rust tests, and all six CAM acceptance cases with zero
failing baseline changes. Its Python stage passed 2,071 tests and hit one
existing 200 ms native-transport subprocess deadline under host load.
The complete Python rerun passed all 2,072 tests on the same candidate,
and the frozen feeds fixture check passed.

### Verification after merging wp23-holes

The CLI build, 11 hole strategy tests, and both posted production sample
tests passed. The slowest cold operation took 787.775 ms. Per-thread gouge
and collisions measured zero. With timing enforcement enabled,
the cold pocket-floor coupon took 35.465 ms against its 50 ms limit.

The manifold cache test verified all nine paths and four thread envelopes
after restart, then regenerated one deliberately corrupted entry. The
cache round-trip also preserved the upstream execution and hole metadata.

`scripts/check.sh --fast` passed 1,203 Rust tests, eight CAM acceptance
cases with zero failing baseline changes, 2,072 Python tests, and the
frozen feeds fixture check. All 38 Workbench JavaScript tests passed.

### Default Workbench jobs after merging main at `80296183`

Fresh STEP uploads on the default machine produced these operation statuses.

| Sample | Generated | Disabled | Refused or blocked |
| --- | ---: | ---: | ---: |
| Bracket | 13 | 8 | 0 |
| Manifold | 10 | 14 | 0 |
| Mold | 3 | 8 | 0 |

Bracket and Manifold use the catalog M5 and M8 thread mills on a machine
without spindle synchronization. The Bracket spot group needed about
21 mm of reach from incoming stock, and the plain Ø6 Manifold bore needed
about 10 mm. Both use the catalog's 22 mm flute spot drill and keep the
retract plane derived from stock.

The CAM server build and focused tests passed, including the multipart
upload regression for all three samples. `scripts/check.sh --fast` passed
1,303 Rust tests, 13 CAM acceptance cases with zero failing baseline
changes, 2,072 Python tests, and the frozen feeds fixture check.

## Upstream gaps

- STEP thread presentation needs a face-linked callout or semantic data to
  establish authored intent. Presentation-only graphics and thread-count
  ratios need additional importer support. The tables cover common cut-tap
  drills. Alternate drill sizes can require a callout.
- Replay measures the cylindrical cutting envelope and synchronized motion.
  Flank geometry, pitch diameter, cutter teeth and tap lead geometry need
  finer tool and thread models for dimensional verification.
- With a clockwise cutter, top-down milling of a right-hand internal
  thread is conventional cutting. A reverse-cutting tool and spindle
  policy would support climb milling in that direction.
- The merged default manifold job plans its outside profile and bottom
  facing with upstream's coarse stock boundary available. The previous
  two-million-triangle refusal did not recur, and the plan now produces ten
  paths including the M8 thread mill. The stock boundary code still
  imposes the triangle cap on exact contours whose native lattice fits
  its lattice budget.
- Automatic suggestions that need a missing strategy or a roughing entry
  stay visible and disabled. These include Mold's primary parallel, steep
  waterline, and rest finishing passes.
