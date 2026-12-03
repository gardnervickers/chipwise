# Wavefront orientation audit

| Checklist item | Status | Finding |
| --- | --- | --- |
| Raster origin and axes | Fixed for the coupon chart | The wavefront maps the blank boundary and tool into a right-handed chart before constructing the unchanged stock raster and chord certificate. It ranks candidate axes using the complete projected section geometry. The Poisson grid is centred on centre-domain boundary moments. An unresolved blank chart retains the input coordinates. The merged evaluator builds its replay stock raster in its own stock-attached chart. |
| Absolute tolerances | Fixed in the planning chart | The chart scales all distances and depths by the tool radius relative to the shared certificate’s reference radius. The wavefront lattice, spatial tolerances and sample spacing are cutter-relative. The merged replay’s travel clearance scales with cutter size and is 0.05 mm at nominal scale. |
| Ring roles from winding | Fixed in wavefront input | Containment nesting sets fill roles. The adapter encodes those roles with the winding expected by the shared fill. Exact wall cut direction uses sampled stock support. |
| Saddle diagonal ties | Fixed in wavefront tracing | An infinitesimal relative isovalue shift assigns an exact bilinear saddle to the high class on either diagonal. The shared marching-squares routine is unchanged. |
| Contour discovery order and sampling phase | Fixed for candidate order | Candidate ranking uses geometric approach distance and full arclength, with a canonical point signature for ties. Wall spans have to be adjacent to the active component and use the same ordering. Closed front stationing starts at the chosen geometric seam. |
| Fixed stride from the traced seam | Checked | Front resampling uses arclength between physical ends or from a selected closed seam. The raw tracing sequence is used to connect edges. |
| Directed trim hysteresis | Checked, residual ordering dependence | Clipping merges the two fragments of a closed trace split at its stored seam. Wall-turn retreat checks both ends. The paired start/end search still tries the directed start alternatives first within an ending rank. This could select a different feasible pair on reflection. |
| Starts at first point, highest Y or presumed left normal | Fixed for closed stations | Closed station choice projects the actual incoming tool pose to the contour. In the absence of an incoming pose a geometry-derived frame picks the seam. Open traversal follows the material side and certification checks climb. |
| Seam phase from angle wrap or library order | Checked | Closed stations are sorted by tool-pose distance and then by geometry in the section frame. The initial path point used as a pose is the operation anchor. It is supplied independently of any contour seam. |
| Tour and link ties from index or heap order | Checked, shared route ties remain | Wavefront component and contour ranking use the section frame. The unchanged link lattice search can still break equal costs by heap order. A rejected stay-down route uses the shared lift path. |
| Posted anisotropic timing | Fixed for wavefront planning | Route ranking in the wavefront chart uses the shared planar timing model. Posted replay remains in the physical axes. |

The audit records the wavefront path and its current dependencies. The coupon gate requires an unchanged independent planar replay on each native twin.

The entry-only continuation uses the incoming and outgoing poses of the verified source descent. The existing region order receives these poses as it does for other entry groups. All six straight- and convex-band paths match their previous replays byte for byte. The round-pocket twins replay the helix and stop at the same first-lap gate. [Round-pocket diagnosis](report.md#round-pocket-diagnosis)

## Analytic startup recheck

The spiral keeps the geometry-attached raster and cutter-relative tolerances. The circle fit sums pose geometry without deriving a seam from the fitting order. The actual end of the verified descent supplies the radial phase and its heading checks the tangent. Material outside the orbit sets the climb direction. Chord stations follow bounded angular and physical spacing from that pose. The startup uses no ring roles, saddle decisions, contour scan order, directed trim, tie selection or posted timing. The existing checks above still apply after the handoff.

On the resumed candidate the band paths and tags match the prior orientation replays byte for byte. The round-pocket twins match the base pose sequence to within 1.5 × 10⁻¹⁴ mm under rotation and 2.5 × 10⁻⁷ mm after undoing reflection and applying the coupon's own horizontal symmetry. Both twins preserve the base's absolute failures. [Stop diagnosis and pictures](report.md#round-pocket-stop-after-the-analytic-spiral)

## Closed-lap recheck

The refined enclosed grid has the same intrinsic origin and axes as the coarse grid. Its pitch uses the physical stepover and the stock raster’s tool-relative pitch. The two directional derivatives enter a Euclidean norm, so exchanging or reflecting the grid axes leaves the level predictor unchanged. Lap smoothing uses wrapped neighbours in arc length. Moving the seam does not create a fixed endpoint in the filter. The actual incoming pose still anchors closed station selection. The exact wall keeps the certified vector contour and stock-side direction test. The other checklist items retain the results and limitations above.

The six band paths and tags match the previous replay byte for byte. The round-pocket rotation and reflection now both pass the absolute gates, with unchanged family counts and matching poses after accounting for the pocket symmetry. [Coupon comparisons](coupons.md#verified-through-the-round-pocket)
