# STEP surface evaluation for finishing guides

11 December 2026 · #377 · [Saddle study](2026-12-11-saddle.md) · [Rust client](../../crates/chipwise/examples/saddle/main.rs)

## Decision

Expose trimmed spline patches to interested Rust strategies. Keep contact location, clearance and verification on the existing path. On the saddle this lets the client recover the guide offset from imported geometry while the reference remains independently defined by the equation z = xy/25. There is no need for a separate, exact copy of the CAM pipeline.

A useful next experiment would locate the residual error at each stage, first contact height, then posted motion and finally replay. The two-patch trial suggests that more accurate normals alone will not remove the entire residual.

## What a strategy can ask

Look up a FaceId on the operation's current part. The borrowed face evaluates native UV or projects along a direction over a finite positive interval in part-frame mm. It returns the surface point, UV, both first partials, outward normal and interior or boundary classification. The caller chooses the face, including at a shared edge. A guide should handle a missing, singular or ambiguous sample explicitly. The saddle example refuses the requested experimental strategy if its required normals cannot be found. The ordinary mesh strategies continue to work without an evaluator.

The exact model is supplied by the pinned STEP reader. On first request a thread-safe cell reopens the retained bytes for the selected product. It holds the Rust geometry or its load error for the lifetime of that source. Body selections share geometry and retain their original face slots. Each lookup checks membership. There is no callback into a thread-affine CAD session. Face keys include source digest, product, reader and evaluator versions and face number. The operation cache also keys the active mesh and analysis. This experiment uses ordinary uncached strategy registration.

## Periodic trims and overlapping branches (#402)

The evaluator unwraps sampled trim edges once in normalized parameters. Both the boundary test and crossing parity use the same lifted segments. A trim may cross the U or V seam, including around a hole. A pair of winding loops can enclose a band. A segment exactly half a turn long admits two shortest lifts, so the evaluator declines it. On surfaces closed in both directions it accepts only loops contained in one period in each direction.

Ray projection now refines candidates in native parameters. It discards points outside the trim before classifying grazing and comparing roots. Two parameters that meet at one spatial point can represent separate branches. The evaluator accepts a single retained branch and reports ambiguity when both remain. Equivalent seam parameters count once. The face caches a grid of up to 131,072 samples over its knot spans. Larger grids report ambiguity. The grid bounds are estimates and can miss small features.

The regressions compare a rational cylinder in both parameter orders with independent interval membership, then exercise a folded cubic with two roots at the same point and a cubic with a tangent and a crossing. Evaluator version 2 invalidates old face cache keys. The clearance path continues to use the mesh.

## Measurements from the original open-patch experiment

Reproduce the geometry check with `nix develop -c cargo nextest run --cargo-profile quick -p chipwise --test freeform --success-output immediate`. Each independent mesh supplies triangle centroid XY stations on both faces. Project down onto the spline and compare against the analytic point and normal. Deflection is the requested tessellation setting. All maxima below are samples.

| Deflection (mm) | Triangles | Largest facet height error (µm) | Largest distance between unit facet and analytic normals | Largest spline point error (mm) |
|---:|---:|---:|---:|---:|
| 0.040 | 80 | 18.52 | 0.0664 | < 1e-12 |
| 0.004 | 472 | 2.46 | 0.0231 | < 1e-12 |

Run `nix develop -c cargo run --profile quick -p chipwise --example saddle` for the full matrix. The two tessellations above test the evaluator in isolation. The 24 posted runs use the normal production mesh with two separate chord spacings and two grid phases for the measurement. The setup is fixed and vertical. The saddle's face IDs, seam location, sampling stations and dimensions remain fixture-specific.

All 24 combinations released a program and replayed. Maximum sampled vertical excess over both grid phases, both chord spacings and all three profiles was 36.4 µm for the 3 mm ball and 31.9 µm for the 6 mm ball with imported normals. With the same rows and no offset, it was 46.1 and 93.6 µm respectively. No sampled gouge appeared in those comparisons. On the PM728VT the 6 mm result took 34.0 estimated seconds versus 28.7 for identical rows without offsets. Accuracy and time differ by machine and cutter.

Compared with the earlier hard-coded-normal study, the 3 mm normal-offset program changed from 1808 to 1805 decoded moves. The measured peak excess agrees to 0.1 µm. These runs do not establish byte-identical programs or isolate the cause of the move-count change.

## Limits

- Numerical first derivatives describe the underlying spline. Trim parity and boundary classification use sampled UV loops. A boundary sample is not a certified trim tolerance.
- Degenerate tangents cannot supply a normal. Multiple resolved crossings are ambiguous. A seam relies on adjacent trim samples being less than half a period apart along the intended path. Closure is inferred from sampled end curves.
- Sharp internal knots can have one-sided derivatives. No continuity or curvature bound is claimed. A ray miss is insufficient evidence of an unobstructed move.
- Surface queries do not authorize stock removal. Physical machining, continuous rotary finishing, and end-to-end tessellation sensitivity remain separate tests.
