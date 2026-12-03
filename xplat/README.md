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
