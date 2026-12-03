# Cross-platform comparison data (x86_64)

Side branch with x86_64 reference data for comparing Chipwise output
on aarch64 (macOS). It shares no history with `main`, and nothing here
is meant to merge.

## mold flat-finish target (`x86/mold-flat_finish-c4c5.json`)

These are the raw resolved values for the mold/top flat-finish target
`top-flat_finish-c4c5dd7eb1aa8c2b`. On aarch64, its capture summary
sums differ by +8.9386 (about 6e-4 relative). The file holds:

- `targets`: the `target_resolution` capture's resolved geometry for
  `mold/top/default/…` and `mold/top/flat_finish/retarget/…`.
- `cutting`: the `cutting_capture` target, calculate output and
  updated calculated/params/readouts/regions for each material and
  machine. A repeated target is replaced by a note.

The values were dumped at `claude/capture-stable` cfb207b5 (main
d6c1cf39 plus the capture commits). A temporary, uncommitted hook in
`Capture::record` (target_resolution) and `Capture::job_case`
(cutting_capture) wrote the raw JSON when the case name started with
`mold/top/`.

`x86/mold-flat_finish-c4c5.json` has the same shape as the arm64 dump on
`claude/xplat-arm64-dumps` (`xplat/arm64/mold-flat_finish-c4c5.json`): the
pretty-printed geometry value of `mold/top/default/top-flat_finish-c4c5dd7eb1aa8c2b`.
`x86/mold-flat_finish-c4c5-cases.json` has all ten affected cases, including
the cutting rows.

### Diff against arm64 (db001c2a)

- These keys are identical: `kind`, `top_z`, `floor_z`, `web_mm`,
  `surface_error_mm`, `feature_floor_z`, `target_faces`, `target_key`,
  `faces`, `top_face` and `face_ranges`. Every face keeps its triangle count.
- `flat_levels` has the same single level: z -5.0, face 28, 38 triangles,
  the same area (344.905279725 mm²). 4 of the 38 triangles differ, because
  the same planar face is split along other diagonals. Its triangle floats
  sum to 7499.87 on x86 and 7504.3393 on arm64 (+4.4693). The level lists
  them twice (`triangles` and `triangles_by_face`), which accounts for the
  +8.9386 in the capture sums.
- `positions` holds the same 4949 vertices, but only 2071 sit at the same
  index, because the mesher inserts them in a different order. Two vertices
  differ in value, both on curved face 17: x86 (94.0694, 54.3431, -1.6962)
  and (74.2477, 47.2886, -5.6632), arm64 (93.8544, 55.261, -1.6962) and
  (74.1905, 47.384, -5.6632). These are refinement points placed
  differently.
- `indices` differ on faces 17 (curved) and 28 (planar). Every other face
  has the same triangles.

Diagnosis: the triangulation alone differs, and the planner's level and
region choices (levels, Z values, faces, floor) are identical. Planar
face 28 has identical rounded vertices but different diagonals. That is a
Delaunay tie on cocircular points whose raw, pre-rounding coordinates
differ in their last bits (arc boundary points come from sin/cos).
Curved face 17 also places two refinement points differently.

## x86_64 plan/.ngc baseline at main d6c1cf39

Built at commit d6c1cf39 on x86_64-unknown-linux-gnu with `rustc 1.98.1 (48a229cea 2026-09-01)`
(the project Nix shell), `cargo build --locked --profile ci -p chipwise-cam-server --bin chipwise-cam`.

Contents, under `x86/d6c1cf39/`:
- `ngc/*.ngc.gz`: the posted programs (`gunzip -k` to compare). The
  "all operations" jobs are refused at export, so only the default jobs
  have programs. The refusal text is in `stderr/*-all-post.err`.
- `outcomes/<sample>-<job>.json`: `operation_outcomes`, `warnings`,
  `readiness` and `export` from each plan JSON (sorted keys).
- `stderr/`: stderr of every plan and post run.
- `sha256sums.txt`: SHA-256 of every .ngc, plan JSON and span extract.
  The plan JSONs (up to 270 MB) and span extracts are not committed.
  Compare hashes first; the outcomes and programs show where a hash
  differs.

`tools/run.sh` is the exact script I ran, as
`tools/run.sh <chipwise-cam binary> <out dir> <repo root>`. For each
of bracket, manifold and mold, and each of the default job (no
`--job`) and the all-operations job (`--job tools/jobs/<sample>-all.json`),
it runs:

    <bin> plan <repo>/cam/samples/<sample>.step [--job ...] --out <out>/<sample>-<job>-plan.json
    <bin> post <repo>/cam/samples/<sample>.step [--job ...] --out <out>/<sample>-<job>-post
    python3 tools/spans.py <out>/<sample>-<job>-plan.json > <out>/<sample>-<job>-spans.json

On the Mac, from a checkout at d6c1cf39 with `cam/vendor` present:

    nix develop -c cargo build --locked --profile ci -p chipwise-cam-server --bin chipwise-cam
    git show origin/claude/xplat-ngc-x86-d6c1cf39:xplat/tools/run.sh > /tmp/run.sh   # or check out this branch elsewhere
    # run.sh finds jobs/ and spans.py next to itself; copy xplat/tools/ as a whole.
    xplat/tools/run.sh target/ci/chipwise-cam /tmp/arm64-out "$PWD"
    (cd /tmp/arm64-out && shasum -a 256 */*.ngc *-plan.json *-spans.json) | diff - <this branch>/xplat/x86/d6c1cf39/sha256sums.txt

There are no NixOS-specific paths. Substitute your own output directory
and the path to this branch's `xplat/tools`.

## Triangulation diagnostic (`diag/`, `x86/diag/`)

- `diag/triangulate-diag.patch` applies to the vendored mesher
  (`cam/vendor/specify-core/src/triangulate.rs`, untracked; sha256
  66a6d2d1c72cab375bb27909c47077a1df16f1f8e11c074971439b14bb86dac7
  before patching). With `CHIPWISE_XPLAT_DIAG=1`, each curved
  (refined) face prints its `parameter_scale` components, and the
  uv and spade input position of its first five boundary points, as
  f64 hex bits on stderr. Without the variable it changes nothing.
- `diag/xplat_diag.rs` is an example program. It meshes a STEP file
  and prints, per face, its triangle range and an FNV-1a digest of its
  indices, plus vertex and index totals.

Run it at d6c1cf39 on a separate copy of `cam/vendor`, never the
shared one:

    cp -r cam/vendor /tmp/vendor-diag && rm cam/vendor && ln -s /tmp/vendor-diag cam/vendor   # or patch a private copy
    patch -p1 < diag/triangulate-diag.patch
    mkdir -p crates/chipwise-cam/examples && cp diag/xplat_diag.rs crates/chipwise-cam/examples/
    nix develop -c cargo build --locked --profile ci -p chipwise-cam --example xplat_diag
    for s in manifold mold bracket; do
      CHIPWISE_XPLAT_DIAG=1 target/ci/examples/xplat_diag cam/samples/$s.step > diag-$s.stdout 2> diag-$s.stderr
    done
    diff diag-manifold.stderr <this branch>/xplat/x86/diag/diag-manifold.stderr

The x86 outputs are in `x86/diag/diag-<sample>.{stdout,stderr}`. A
differing `scale` line points at the finite-difference scale
(parameter_scale). Matching scale lines with differing node lines
point at the boundary uv. Matching inputs with differing face digests
point at refinement or the final triangle filters.
