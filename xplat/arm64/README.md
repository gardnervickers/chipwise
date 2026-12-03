# arm64 (aarch64-apple-darwin, M4 Max) run against the x86_64 baseline at main d6c1cf39

Built from `git archive d6c1cf39` with a private copy of `cam/vendor`
(triangulate.rs sha256 66a6d2d1… before patching), the diag patch applied
and `xplat_diag.rs` added. `rustc 1.98.1 (48a229cea 2026-09-01)` from the
project Nix shell, `cargo build --locked --profile ci -p chipwise-cam-server
--bin chipwise-cam` and `-p chipwise-cam --example xplat_diag`. The harness
is the baseline's own `xplat/tools/run.sh` (8567c184), run without
`CHIPWISE_XPLAT_DIAG` (the patch is inert without it). The diag example
then ran with `CHIPWISE_XPLAT_DIAG=1`.

Contents mirror `x86/`: `d6c1cf39/ngc/*.ngc.gz` (default jobs; the
all-operations jobs are refused at export, as on x86),
`d6c1cf39/outcomes/` (same extraction, sorted keys, indent 1),
`d6c1cf39/stderr/`, `d6c1cf39/sha256sums.txt`, `diag/`, and
`diag-compare.py` (per-face classification).

## Results

**Hashes.** Every plan JSON and span extract differs. Of the six programs,
bracket-setup2 and mold-setup2 are byte-identical; bracket-setup1,
manifold-setup1, manifold-setup2 and mold-setup1 differ.

**Outcomes.** All six outcome files are identical to x86, including
statuses, warnings, readiness and export, so the differences are
geometric only.

**G-code.** Every difference is a roughing toolpath:

| program | differing hunks | x86 / arm64 lines | operation |
|---|---|---|---|
| bracket-setup1 | 1 | 1 / 1 | OP 2 Rough stock, a single G1 (X-4.3462 Y65.7575 on x86, X-4.3441 Y65.6979 on arm64) |
| manifold-setup1 | 7 | 55 / 399 | OP 12 Rough floor rest Z-23 |
| manifold-setup2 | 27 | 175 / 144 | OP 4 Rough floor rest Z-9 |
| mold-setup1 | 35 | 117 / 117 | OP 2 Rough stock (31 hunks), plus 4 in a partial-surface-coverage pass |

**Diag (curved faces).**

| sample | curved faces | `scale` differs | same scale, `node` differs | identical inputs | face digests differing |
|---|---|---|---|---|---|
| bracket | 19 | 6 (1, 9, 13, 14, 20, 23) | 2 (16, 17) | 11 | none: the mesh is identical |
| manifold | 22 | 12 | 1 (53) | 9 | 56 only, which is planar and has no diag lines |
| mold | 15 | 7 (0, 5, 14, 16, 17, 18, 27) | 1 (7) | 7 | 0, 14, 17, 18, 27 (scale differs); 19 (identical inputs); 28 (planar) |

Every `scale` difference is in the first `parameter_scale` component only,
in its low bits (for example 401aaaaaa8d3ae7b on x86, 401aaaaaa8d3aff2 on
arm64), which is consistent with libm or finite-difference rounding. Vertex
and index totals match on all three samples.

## Cause, by sample

- **bracket:** not triangulation. The mesh is identical (every face digest
  matches), even though 6 scale lines and 2 node lines differ. The one-line
  G-code change in Rough stock comes after meshing, from planner or roughing
  arithmetic.
- **manifold:** not the curved-face scale or uv. All curved faces mesh
  identically despite 12 scale differences. The only mesh difference is
  planar face 56, which the diag does not instrument; it is probably the
  same cocircular Delaunay tie as mold face 28. The rest-roughing
  differences may come from that face or, as on bracket, from later
  arithmetic. This run cannot tell which.
- **mold:** mixed. Five curved faces with a differing scale line also mesh
  differently (scale). Curved face 19 has identical scale and node inputs
  but a different digest (refinement or final filter). Planar face 28
  differs (the known Delaunay tie).

## Adaptive step dump (claude/xplat-roughing-diag 72e8f8f3)

`bracket-roughing-step-72e8f8f3.txt` is the arm64 output of
`CHIPWISE_XPLAT_NEAR="-4.36875,65.673196,0.0005"`. Its first 17 lines are
bit-identical to `x86/bracket-roughing-step.txt` on that branch, including
the second visit's factor-0.2 candidate at turn 0x3ff4f1a6c638d040 (+75°):
the same end bits, retain load 0x3f87438d9a264406 and score. The first
difference is that candidate's admissibility. Both machines find it
`legal true`, but the chord-load peak is 0x3fa921fb54442d18 (π/64, one
quantum) on x86 and 0 on arm64. 0 is below min 0x3f91df46a2529d39, so
arm64 refuses it and drops to factors 0.13 and 0.08, ending at +45°
(-4.344066, 65.697880).
