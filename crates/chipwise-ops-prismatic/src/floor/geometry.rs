use std::collections::{BTreeMap, BTreeSet};

use chipwise_camcore::{
    pattern::PatternCtx,
    pipeline::{CancellationToken, PlanError, PlanErrorKind, Stage},
    select::Target,
};
use chipwise_geom::{
    Aabb2, Chart, FaceId, Part, Point2, Point3, PointIn, Rigid, SurfaceHint, TriMesh,
    plane2d::{BooleanOp, OffsetOptions, Region2},
    tolerance::ToleranceStage,
};

use super::{FloorOpeningMode, combine, invalid, planar_at};
use chipwise_toolpath::OpId;

/// The working outline must mate its own cap without hairline gaps.
/// The source wire bounds any additional modeled faces requested below it.
#[derive(serde::Serialize)]
pub(super) struct Aperture {
    pub(super) mask: Region2,
    pub(super) nominal: chipwise_geom::Contour2,
}

pub(super) struct Level {
    pub(super) z: f64,
    pub(super) triangles: Vec<usize>,
    /// Whole, unobstructed openings that passed the physical width test.
    pub(super) approved: Option<(f64, Vec<Aperture>)>,
}

pub(super) struct Floors<'a> {
    mesh: &'a TriMesh,
    local: Vec<Point3>,
    epsilon: f64,
    /// Planar faces square to a tilted chart, at the highest of their
    /// vertices. Seen from the tilt, their stored vertices are level only to
    /// the mesh's precision.
    tilted_planes: BTreeMap<FaceId, f64>,
}

/// How far a tilted plane's mesh vertices may stand from its level: mesh
/// positions are stored to 0.1 µm per coordinate.
const TILTED_PLANE_SPREAD_MM: f64 = 0.0005;

impl<'a> Floors<'a> {
    pub(super) fn outline(
        &self,
        triangles: &[usize],
        options: OffsetOptions,
    ) -> Result<Region2, chipwise_geom::plane2d::Plane2dError> {
        Region2::from_projected_triangles(
            triangles.iter().map(|&index| {
                self.mesh.triangles()[index].map(|vertex| self.local[vertex as usize].truncate())
            }),
            options.tolerance_mm,
        )
    }

    /// A hole in a selected floor may be a boss or an unselected flat.
    /// Only project material at or above the rim: a descending side wall
    /// must leave the mouth open to the lower floor.
    pub(super) fn opening_obstacles(
        &self,
        level: &Level,
        near: Aabb2,
        options: OffsetOptions,
    ) -> Result<Region2, chipwise_geom::plane2d::Plane2dError> {
        let rim: BTreeSet<_> = level.triangles.iter().copied().collect();
        let mut triangles = Vec::new();
        for (index, (triangle, face)) in self
            .mesh
            .triangles()
            .iter()
            .zip(self.mesh.face_of())
            .enumerate()
        {
            if rim.contains(&index) {
                continue;
            }
            let vertices = triangle.map(|vertex| self.local[vertex as usize]);
            let epsilon = if self.tilted_planes.contains_key(face) {
                TILTED_PLANE_SPREAD_MM
            } else {
                self.epsilon
            };
            let projected = vertices.map(Point3::truncate);
            if !has_area(projected) || !near.intersects(&Aabb2::from_points(projected)) {
                continue;
            }
            if vertices.iter().all(|p| p.z >= level.z - epsilon) {
                triangles.push(projected);
            } else if vertices.iter().any(|p| p.z > level.z + self.epsilon) {
                let clipped = clip(&vertices, level.z, true);
                for i in 2..clipped.len() {
                    let tri = [clipped[0], clipped[i - 1], clipped[i]].map(Point3::truncate);
                    if has_area(tri) {
                        triangles.push(tri);
                    }
                }
            }
        }
        Region2::from_projected_triangles(triangles, options.tolerance_mm)
    }

    pub(super) fn bounds(&self, level: &Level) -> Aabb2 {
        Aabb2::from_points(level.triangles.iter().flat_map(|&index| {
            self.mesh.triangles()[index].map(|vertex| self.local[vertex as usize].truncate())
        }))
    }

    pub(super) fn new(mesh: &'a TriMesh, frame: Rigid<Part, Chart>) -> Self {
        let local: Vec<_> = mesh
            .vertices()
            .iter()
            .map(|&point| frame.apply_point(PointIn::new(point)).into_inner())
            .collect();
        let magnitude = local
            .iter()
            .map(|p| p.abs().max_element())
            .fold(1.0, f64::max);
        let mut tilted_planes = BTreeMap::new();
        for face in mesh.faces() {
            if !matches!(face.hint, SurfaceHint::Plane { .. } | SurfaceHint::Freeform) {
                continue;
            }
            let (low, high) = mesh
                .face_triangle_ranges(face.id)
                .iter()
                .flat_map(|range| {
                    mesh.triangles()[range.start as usize..range.end as usize]
                        .iter()
                        .flatten()
                })
                .map(|&vertex| local[vertex as usize].z)
                .fold((f64::INFINITY, f64::NEG_INFINITY), |(low, high), z| {
                    (low.min(z), high.max(z))
                });
            // A face square to the chart in the part's own axes keeps exact
            // vertices and is judged triangle by triangle.
            let spread = high - low;
            if spread.is_finite()
                && spread > 256.0 * f64::EPSILON * magnitude
                && spread <= TILTED_PLANE_SPREAD_MM
            {
                tilted_planes.insert(face.id, high);
            }
        }
        Self {
            mesh,
            local,
            epsilon: 256.0 * f64::EPSILON * magnitude,
            tilted_planes,
        }
    }

    pub(super) fn levels(
        &self,
        op: &OpId,
        cancellation: &CancellationToken,
        tolerance: f64,
        target: &Target,
        wanted: Option<f64>,
    ) -> Result<Vec<Level>, PlanError> {
        let selected = match target {
            Target::WholePart => None,
            Target::Faces(faces) => {
                for face in faces {
                    if self.mesh.face_triangle_ranges(*face).is_empty() {
                        return Err(PlanError::new(
                            op,
                            Stage::Pattern,
                            None,
                            PlanErrorKind::InvalidInput,
                            format!("Selected floor face {} has no triangles.", face.0),
                        ));
                    }
                }
                Some(faces.iter().copied().collect::<BTreeSet<_>>())
            }
        };
        let hints: BTreeMap<_, _> = self
            .mesh
            .faces()
            .iter()
            .map(|face| (face.id, face.hint))
            .collect();
        let mut floors = Vec::new();
        for (index, (&triangle, face)) in self
            .mesh
            .triangles()
            .iter()
            .zip(self.mesh.face_of())
            .enumerate()
        {
            if index % 4096 == 0 {
                cancellation.check(op, Stage::Pattern)?;
            }
            if selected.as_ref().is_some_and(|faces| !faces.contains(face))
                || !matches!(
                    hints.get(face),
                    None | Some(SurfaceHint::Plane { .. } | SurfaceHint::Freeform)
                )
            {
                continue;
            }
            let [a, b, c] = triangle.map(|vertex| self.local[vertex as usize]);
            let normal = (b - a).cross(c - a);
            let high = a.z.max(b.z).max(c.z);
            let low = a.z.min(b.z).min(c.z);
            let high = match self.tilted_planes.get(face) {
                Some(&level) if normal.z > 0.0 && high - low <= TILTED_PLANE_SPREAD_MM => level,
                _ if normal.z <= 0.0
                    || normal.truncate().length() > normal.z * 1.0e-6
                    || high - low > self.epsilon =>
                {
                    continue;
                }
                _ => high,
            };
            if wanted.is_some_and(|z| (z - high).abs() > tolerance.max(self.epsilon)) {
                continue;
            }
            floors.push((high, index));
        }
        floors.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
        let mut levels: Vec<Level> = Vec::new();
        for (z, triangle) in floors {
            if let Some(level) = levels.last_mut()
                && (level.z - z).abs() <= self.epsilon
            {
                level.triangles.push(triangle);
            } else {
                levels.push(Level {
                    approved: None,
                    z,
                    triangles: vec![triangle],
                });
            }
        }
        if let Some(z) = wanted
            && let Some(nearest) = levels
                .iter()
                .min_by(|a, b| (a.z - z).abs().total_cmp(&(b.z - z).abs()))
        {
            let nearest = nearest.z;
            levels.retain(|level| level.z == nearest);
        }
        Ok(levels)
    }

    /// Each tool-centre area and its optional extension past open edges.
    /// Off-edge centres have no extension of their own.
    pub(super) fn regions(
        &self,
        ctx: &PatternCtx<'_>,
        level: &Level,
        tip: f64,
        corner: f64,
        wall: f64,
        opening_mode: FloorOpeningMode,
        run_out: f64,
        options: OffsetOptions,
    ) -> Result<Vec<(Region2, Option<Region2>)>, PlanError> {
        let outline = self
            .outline(&level.triangles, options)
            .map_err(|error| planar_at(ctx, "selected floor outline", error))?;
        let reach = ctx.cutter.profile().max_radius() - corner;
        let pad = 4.0 * options.tolerance_mm;
        let expanded = super::openings::expanded_centres(
            ctx,
            self,
            level,
            &outline,
            opening_mode,
            reach - pad,
            options,
        )?;
        let region = expanded.as_ref().unwrap_or(&outline);
        let centres = self.reachable(ctx, region.clone(), tip, corner, wall, options)?;
        let mut areas = Vec::new();
        // An overhanging centre must clear all raised material. Compute
        // this independently of run-out: narrow shelves can need an
        // off-edge pass even when boundary cleanup disables run-out.
        if &centres != region && reach > pad {
            let window = region.bounds().expanded(reach.max(run_out) + pad);
            let bounds = Region2::rectangle(window.min, window.max)
                .map_err(|error| planar_at(ctx, "floor extension bounds", error))?;
            // This window only prunes candidate patches. If its boundary
            // cannot be resolved, retain every patch for the full clearance
            // check below. Never infer empty space from a failed operation.
            let outside = match self.reachable(ctx, bounds, tip, corner, wall, options) {
                Ok(possible) => possible
                    .boolean(region, BooleanOp::Difference, options)
                    .ok()
                    .map(|result| result.region),
                Err(e) if e.kind == PlanErrorKind::ToleranceNotAchievable => None,
                Err(e) => return Err(e),
            };
            if outside.as_ref().is_some_and(|r| r.components().is_empty()) {
                if !centres.components().is_empty() {
                    areas.push((centres, None));
                }
                return Ok(areas);
            }
            // A shelf can narrow along its length, or share its level with
            // a wider flat. Add off-edge centres only where an ordinary
            // centre cannot bring the flat bottom over the selected face.
            // Allow for the wall shadow's padding and the return offset.
            // Coincident boundaries can otherwise leave rounding strips.
            let covered = centres
                .offset(
                    reach + 2.0 * pad + centres.approximation().total_error_mm(),
                    options,
                )
                .map_err(|error| planar_at(ctx, "floor coverage", error))?
                .region;
            // A centre may cross a void, but the void itself never needs
            // coverage. Only the selected faces can demand off-edge passes.
            let mut remaining = combine(ctx, &outline, &covered, BooleanOp::Difference, options)?;
            // A gap on one side does not warrant dilating every tiny
            // unreachable remnant in the other corners of a pocket.
            remaining.retain_components(|patch| {
                let window = patch.outer.bounds().expanded(reach + pad);
                outside.as_ref().is_none_or(|area| {
                    area.components()
                        .iter()
                        .any(|c| window.intersects(&c.outer.bounds()))
                })
            });
            if !remaining.components().is_empty() {
                // Require resolvable overlap with the floor. Preserve its
                // openings and recheck the full cutter against raised material.
                let candidates = grow(ctx, &remaining, region, reach - pad, options)?;
                let overhang = self.reachable(ctx, candidates, tip, corner, wall, options)?;
                if !overhang.components().is_empty() {
                    areas.push((overhang, None));
                }
            }
        }
        if !centres.components().is_empty() {
            let extension = if run_out > 0.0 {
                // Prefer the tighter envelope around reachable centres.
                // An equal outward offset can collapse the wall shadow's
                // rounded corners back to points. In that case construct
                // the run-out from the original face instead. Both keep
                // its openings and reapply the full wall clearance.
                let grown = match grow(ctx, &centres, region, run_out, options) {
                    Err(e)
                        if e.kind == PlanErrorKind::ToleranceNotAchievable
                            && &centres != region =>
                    {
                        grow(ctx, region, region, run_out, options)?
                    }
                    result => result?,
                };
                Some(self.reachable(ctx, grown, tip, corner, wall, options)?)
            } else {
                None
            };
            areas.insert(0, (centres, extension));
        }
        Ok(areas)
    }

    /// The tool-centre area over `region` clear of the part that stands
    /// above the tip, by the cutter's radius and the wall allowance.
    fn reachable(
        &self,
        ctx: &PatternCtx<'_>,
        mut region: Region2,
        tip: f64,
        corner: f64,
        wall: f64,
        options: OffsetOptions,
    ) -> Result<Region2, PlanError> {
        // Free edges stay open: only the part that stands above the tip
        // gets a cutter offset. Vertical faces have zero projected area.
        // On a closed part their material-side projection is already
        // supplied by the cap or overhanging geometry above them.
        let radius = ctx.cutter.profile().max_radius();
        let near = region
            .bounds()
            .expanded(radius + wall + 4.0 * options.tolerance_mm);
        let obstacles: Vec<_> = self
            .mesh
            .triangles()
            .iter()
            .map(|triangle| triangle.map(|vertex| self.local[vertex as usize]))
            .filter(|triangle| {
                triangle.iter().any(|p| p.z > tip + self.epsilon)
                    && near.intersects(&Aabb2::from_points(triangle.map(Point3::truncate)))
                    && has_area(triangle.map(Point3::truncate))
            })
            .collect();

        region = self.subtract_shadow(
            ctx,
            region,
            &obstacles,
            [tip + corner, f64::INFINITY],
            radius + wall,
            options,
        )?;
        if corner == 0.0 || region.components().is_empty() {
            return Ok(region);
        }

        // The bull nose radius increases monotonically over the corner, then
        // is constant. Clip the mesh to bands spaced in radius, using the exact
        // circle inverse to place their Z boundaries. Dilating each band by
        // its upper radius conservatively bounds the true cutter footprint.
        let radial_error = ctx.tolerance.share(ToleranceStage::Contact) * 0.5;
        let count = (corner / radial_error).ceil().max(1.0);
        let low_obstacles: Vec<_> = obstacles
            .into_iter()
            .filter(|triangle| triangle.iter().any(|point| point.z < tip + corner))
            .collect();
        if low_obstacles.is_empty() {
            return Ok(region);
        }
        if !count.is_finite() || count > 8192.0 {
            return Err(invalid(
                ctx,
                "The bull-nose corner requires more resolution than this finish tolerance supports.",
            ));
        }
        let elevation = |radial: f64| {
            let radial = radial.min(corner);
            tip + radial * radial / (corner + ((corner - radial) * (corner + radial)).sqrt())
        };
        for band in (1..=count as u32).rev() {
            ctx.cancellation.check(ctx.op, Stage::Pattern)?;
            let high = corner * f64::from(band) / count;
            let low = corner * f64::from(band - 1) / count;
            let upper_radius = ctx
                .cutter
                .profile()
                .radius_at(elevation(high) - tip)
                .unwrap_or(radius - corner + high);
            region = self.subtract_shadow(
                ctx,
                region,
                &low_obstacles,
                [elevation(low), elevation(high)],
                upper_radius + wall,
                options,
            )?;
            if region.components().is_empty() {
                break;
            }
        }
        Ok(region)
    }

    fn subtract_shadow(
        &self,
        ctx: &PatternCtx<'_>,
        region: Region2,
        obstacles: &[[Point3; 3]],
        [low, high]: [f64; 2],
        radius: f64,
        options: OffsetOptions,
    ) -> Result<Region2, PlanError> {
        let shadow = Region2::from_projected_triangles(
            obstacles
                .iter()
                .filter(|triangle| {
                    triangle.iter().any(|point| point.z > low + self.epsilon)
                        && triangle.iter().any(|point| point.z <= high)
                })
                .flat_map(|triangle| {
                    let lower = clip(triangle, low, true);
                    let clipped = if high.is_finite() {
                        clip(&lower, high, false)
                    } else {
                        lower
                    };
                    let first = clipped.first().copied().unwrap_or(Point3::ZERO).truncate();
                    (1..clipped.len().saturating_sub(1))
                        .map(move |i| [first, clipped[i].truncate(), clipped[i + 1].truncate()])
                })
                .filter(|triangle| has_area(*triangle)),
            options.tolerance_mm,
        )
        .map_err(|error| planar_at(ctx, "shadow of the part above the floor", error))?;
        if shadow.components().is_empty() {
            return Ok(region);
        }
        let padding = 4.0 * options.tolerance_mm + shadow.approximation().total_error_mm();
        let exclusion = shadow
            .offset(radius + padding, options)
            .map_err(|error| planar_at(ctx, "wall clearance offset", error))?
            .region;
        combine(ctx, &region, &exclusion, BooleanOp::Difference, options)
    }
}

/// Grow `region` by `reach`, keeping openings without a cap.
fn grow(
    ctx: &PatternCtx<'_>,
    region: &Region2,
    floor: &Region2,
    reach: f64,
    options: OffsetOptions,
) -> Result<Region2, PlanError> {
    let grown = region
        .offset(reach, options)
        .map_err(|error| planar_at(ctx, "floor run-out past open edges", error))?
        .region;
    let holes: Vec<_> = floor
        .components()
        .iter()
        .flat_map(|component| component.holes.iter().cloned())
        .collect();
    if holes.is_empty() {
        return Ok(grown);
    }
    let holes = Region2::from_contours(holes, options.tolerance_mm)
        .map_err(|error| planar_at(ctx, "floor holes", error))?;
    combine(ctx, &grown, &holes, BooleanOp::Difference, options)
}

fn has_area([a, b, c]: [Point2; 3]) -> bool {
    (b - a).perp_dot(c - a).abs()
        > 64.0 * f64::EPSILON * (b - a).length_squared().max((c - a).length_squared())
}

fn clip(polygon: &[Point3], z: f64, above: bool) -> Vec<Point3> {
    let mut output = Vec::with_capacity(5);
    let inside = |p: Point3| if above { p.z >= z } else { p.z <= z };
    for (&a, &b) in polygon.iter().zip(polygon.iter().cycle().skip(1)) {
        if inside(a) != inside(b) && a.z != z && b.z != z {
            // A shared edge yields the same intersection in either winding.
            let (low, high) = if a.z < b.z { (a, b) } else { (b, a) };
            let mut point = low.lerp(high, (z - low.z) / (high.z - low.z));
            point.z = z;
            output.push(point);
        }
        if inside(b) {
            output.push(b);
        }
    }
    output
}

#[cfg(test)]
mod tests {
    use chipwise_camcore::chart::PlaneChart;
    use chipwise_cutter::{Cutter, CutterShape};
    use chipwise_geom::{FaceId, FaceInfo, glam::DQuat, tolerance::ToleranceBudget};
    use chipwise_toolpath::OpId;

    use super::*;

    #[test]
    fn floor_clearance_keeps_a_diagonal_shadow_that_collapses_on_the_grid() {
        let ledge = [
            Point3::new(2.0, 2.0, 1.0),
            Point3::new(8.0, 8.0, 1.0),
            Point3::new(2.0, 2.0 + 1e-10, 2.0),
        ];
        let mesh = TriMesh::new(
            ledge.to_vec(),
            vec![[0, 1, 2]],
            vec![FaceId(1)],
            vec![FaceInfo {
                id: FaceId(1),
                hint: SurfaceHint::Freeform,
            }],
            Default::default(),
        )
        .unwrap();
        let frame = Rigid::from_rotation_translation(DQuat::IDENTITY, Point3::ZERO).unwrap();
        let chart = PlaneChart::new(frame);
        let cutter = Cutter::new(CutterShape::Flat { diameter: 2.0 }, 3.0).unwrap();
        let ctx = PatternCtx {
            op: &OpId("test-floor".into()),
            chart: &chart,
            region: None,
            cutter: &cutter,
            tolerance: &ToleranceBudget::finishing(),
            stock: None,
            depth: 0.0,
            cancellation: &Default::default(),
        };
        let geometry = Floors::new(&mesh, frame.inverse());
        let window = Region2::rectangle(Point2::ZERO, Point2::splat(10.0)).unwrap();
        let reachable = geometry
            .reachable(&ctx, window, 0.0, 0.0, 0.15, OffsetOptions::default())
            .unwrap();
        let normal = Point2::new(-1.0, 1.0).normalize();
        assert!(reachable.signed_clearance(Point2::splat(5.0) + 1.149 * normal) < 0.0);
        assert!(reachable.signed_clearance(Point2::splat(5.0) + 1.151 * normal) > 0.0);
        assert!(reachable.signed_clearance(Point2::new(2.0, 8.0)) > 0.0);
    }

    #[test]
    fn floor_shadow_uses_bull_corner_at_the_programmed_axial_allowance() {
        // A short ledge above the floor intersects the torus, below the flank.
        let rectangle = |x0, x1, z| {
            [
                Point3::new(x0, 0.0, z),
                Point3::new(x1, 0.0, z),
                Point3::new(x1, 10.0, z),
                Point3::new(x0, 10.0, z),
            ]
        };
        let mesh = TriMesh::new(
            [rectangle(0.0, 10.0, 0.0), rectangle(4.0, 10.0, 0.2)].concat(),
            vec![[0, 1, 2], [0, 2, 3], [4, 5, 6], [4, 6, 7]],
            vec![FaceId(1), FaceId(1), FaceId(2), FaceId(2)],
            [FaceId(1), FaceId(2)]
                .into_iter()
                .map(|id| FaceInfo {
                    id,
                    hint: SurfaceHint::Freeform,
                })
                .collect(),
            Default::default(),
        )
        .unwrap();
        let frame = Rigid::from_rotation_translation(DQuat::IDENTITY, Point3::ZERO).unwrap();
        let chart = PlaneChart::new(frame);
        let cutter = Cutter::new(
            CutterShape::Bull {
                diameter: 2.0,
                corner_radius: 0.5,
            },
            3.0,
        )
        .unwrap();
        let budget = ToleranceBudget::finishing();
        let ctx = PatternCtx {
            op: &OpId("test-floor".into()),
            chart: &chart,
            region: None,
            cutter: &cutter,
            tolerance: &budget,
            stock: None,
            depth: 0.0,
            cancellation: &Default::default(),
        };
        let geometry = Floors::new(&mesh, frame.inverse());
        for (axial, x_boundary) in [(0.0, 2.95), (0.1, 3.05)] {
            let level = geometry
                .levels(
                    ctx.op,
                    ctx.cancellation,
                    ctx.tolerance.total(),
                    &Target::Faces(vec![FaceId(1)]),
                    None,
                )
                .unwrap()
                .remove(0);
            let region = geometry
                .regions(
                    &ctx,
                    &level,
                    axial,
                    0.5,
                    0.15,
                    FloorOpeningMode::Keep,
                    0.0,
                    OffsetOptions::default(),
                )
                .unwrap()
                .remove(0)
                .0;
            assert!(region.signed_clearance(Point2::new(x_boundary - 0.002, 5.0)) > 0.0);
            assert!(region.signed_clearance(Point2::new(x_boundary + 0.002, 5.0)) < 0.0);
            assert!(
                region.signed_clearance(Point2::new(0.01, 5.0)) > 0.0,
                "Free edge stays accessible"
            );
        }
    }

    /// A 10 mm square floor with a block standing 2 mm above it along its
    /// +X edge, its other three edges open. With a 2 mm cutter and 0.15 mm
    /// left on walls, the run-out carries the cutter 1.15 mm past each open
    /// edge, clear of the face and the wall stock, and stops short of the
    /// block as the floor's own area does.
    #[test]
    fn run_out_passes_open_edges_and_stops_at_walls() {
        let rectangle = |x0, x1, z| {
            [
                Point3::new(x0, 0.0, z),
                Point3::new(x1, 0.0, z),
                Point3::new(x1, 10.0, z),
                Point3::new(x0, 10.0, z),
            ]
        };
        let mesh = TriMesh::new(
            [rectangle(0.0, 10.0, 0.0), rectangle(10.0, 14.0, 2.0)].concat(),
            vec![[0, 1, 2], [0, 2, 3], [4, 5, 6], [4, 6, 7]],
            vec![FaceId(1), FaceId(1), FaceId(2), FaceId(2)],
            [FaceId(1), FaceId(2)]
                .into_iter()
                .map(|id| FaceInfo {
                    id,
                    hint: SurfaceHint::Freeform,
                })
                .collect(),
            Default::default(),
        )
        .unwrap();
        let frame = Rigid::from_rotation_translation(DQuat::IDENTITY, Point3::ZERO).unwrap();
        let chart = PlaneChart::new(frame);
        let cutter = Cutter::new(CutterShape::Flat { diameter: 2.0 }, 3.0).unwrap();
        let budget = ToleranceBudget::finishing();
        let ctx = PatternCtx {
            op: &OpId("test-floor-run-out".into()),
            chart: &chart,
            region: None,
            cutter: &cutter,
            tolerance: &budget,
            stock: None,
            depth: 0.0,
            cancellation: &Default::default(),
        };
        let geometry = Floors::new(&mesh, frame.inverse());
        let level = geometry
            .levels(
                ctx.op,
                ctx.cancellation,
                ctx.tolerance.total(),
                &Target::Faces(vec![FaceId(1)]),
                None,
            )
            .unwrap()
            .remove(0);
        let areas = geometry
            .regions(
                &ctx,
                &level,
                0.0,
                0.0,
                0.15,
                FloorOpeningMode::Keep,
                1.15,
                OffsetOptions::default(),
            )
            .unwrap();
        let [(centres, Some(grown))] = areas.as_slice() else {
            panic!("the wall allowance should not create a separate overhang");
        };
        let near = |a: f64, b: f64| (a - b).abs() < 0.01;
        let bounds = centres.bounds();
        assert!(
            near(bounds.min.x, 0.0) && near(bounds.max.x, 8.85),
            "{bounds:?}"
        );
        assert!(
            near(bounds.min.y, 0.0) && near(bounds.max.y, 10.0),
            "{bounds:?}"
        );
        let bounds = grown.bounds();
        assert!(near(bounds.min.x, -1.15), "{bounds:?}");
        assert!(
            near(bounds.min.y, -1.15) && near(bounds.max.y, 11.15),
            "{bounds:?}"
        );
        // Beside the block the run-out ends where the floor's area does.
        for (x, inside) in [(8.8, true), (8.9, false)] {
            assert_eq!(
                grown.signed_clearance(Point2::new(x, 5.0)) > 0.0,
                inside,
                "{x}"
            );
        }
    }

    fn rectangle(x0: f64, x1: f64, y0: f64, y1: f64, z: f64) -> [Point3; 4] {
        [
            Point3::new(x0, y0, z),
            Point3::new(x1, y0, z),
            Point3::new(x1, y1, z),
            Point3::new(x0, y1, z),
        ]
    }

    fn patches(faces: &[[Point3; 4]]) -> TriMesh {
        let count = faces.len() as u32;
        TriMesh::new(
            faces.concat(),
            (0..count)
                .flat_map(|i| {
                    let a = 4 * i;
                    [[a, a + 1, a + 2], [a, a + 2, a + 3]]
                })
                .collect(),
            (0..count).flat_map(|i| [FaceId(i); 2]).collect(),
            (0..count)
                .map(|i| FaceInfo {
                    id: FaceId(i),
                    hint: SurfaceHint::Freeform,
                })
                .collect(),
            Default::default(),
        )
        .unwrap()
    }

    #[test]
    fn run_out_requires_space_for_the_cutter_beyond_the_floor() {
        let frame = Rigid::from_rotation_translation(DQuat::IDENTITY, Point3::ZERO).unwrap();
        let chart = PlaneChart::new(frame);
        let cutter = Cutter::new(CutterShape::Flat { diameter: 2.0 }, 3.0).unwrap();
        let ctx = PatternCtx {
            op: &OpId("floor-exit".into()),
            chart: &chart,
            region: None,
            cutter: &cutter,
            tolerance: &ToleranceBudget::finishing(),
            stock: None,
            depth: 0.0,
            cancellation: &Default::default(),
        };
        // The same pocket and island, with a closed wall, a gap narrower
        // than the cutter, then a doorway wide enough for genuine run-out.
        for gap in [0.0, 1.5, 6.0] {
            let mesh = patches(&[
                rectangle(0., 24., 0., 20., 0.),
                rectangle(-6., 0., 0., 20., 2.),
                rectangle(-6., 30., -6., 0., 2.),
                rectangle(-6., 30., 20., 26., 2.),
                rectangle(24., 30., 0., 10. - gap / 2., 2.),
                rectangle(24., 30., 10. + gap / 2., 20., 2.),
                rectangle(9., 14., 8., 12., 2.),
            ]);
            let geometry = Floors::new(&mesh, frame.inverse());
            let level = geometry
                .levels(
                    ctx.op,
                    ctx.cancellation,
                    ctx.tolerance.total(),
                    &Target::Faces(vec![FaceId(0)]),
                    None,
                )
                .unwrap()
                .remove(0);
            let areas = geometry
                .regions(
                    &ctx,
                    &level,
                    0.,
                    0.,
                    0.,
                    FloorOpeningMode::Keep,
                    1.,
                    OffsetOptions::default(),
                )
                .unwrap();
            let (centres, extension) = &areas[0];
            assert_eq!(centres.components()[0].holes.len(), 1);
            if gap < 2.0 {
                assert!(extension.is_none());
            } else {
                assert!(extension.as_ref().unwrap().bounds().max.x > 24.9);
            }
        }
    }

    #[test]
    fn stepped_floor_resolution_groups_only_picked_faces_in_the_cutting_frame() {
        // Chart (u,v,z) maps to part (z + 10,u,v). Three selected flats
        // share two levels. The unselected patch also lies on the high one.
        let mut stepped = [8., 6., 8., 8.]
            .map(|x| rectangle(0., 4., 0., 5., x).map(|p| Point3::new(p.z, p.x, p.y)));
        for (i, face) in stepped.iter_mut().enumerate() {
            for p in face {
                p.y += 6. * i as f64;
            }
        }
        let mesh = patches(&stepped);
        let frame = Rigid::from_axes(
            Point3::new(10., 0., 0.),
            chipwise_geom::Unit3::Y,
            chipwise_geom::Unit3::Z,
            1e-9,
        )
        .unwrap();
        let resolution = super::super::FloorResolution::resolve(
            &mesh,
            frame,
            0.01,
            &Target::Faces(vec![FaceId(2), FaceId(1), FaceId(0)]),
            None,
            0.125,
            &OpId("stepped".into()),
            &Default::default(),
        )
        .unwrap();
        let planes = resolution.planes();
        let [high, low] = planes.as_ref() else {
            panic!("two selected levels")
        };
        assert_eq!(high.faces, BTreeSet::from([FaceId(0), FaceId(2)]));
        assert_eq!(low.faces, BTreeSet::from([FaceId(1)]));
        assert_eq!((high.nominal_floor_z, high.cut_z), (-2., -1.875));
        assert_eq!((low.nominal_floor_z, low.cut_z), (-4., -3.875));
    }

    #[test]
    fn rows_reach_the_narrow_end_of_a_taper_beside_a_wall() {
        use super::super::{
            FloorDirection, FloorFinish, FloorOpeningMode, FloorOptions, FloorPattern, Pass,
        };

        // The wall is at X=0. The shelf tapers from 5 to 0.5 mm over 45 mm.
        let mut shelf = rectangle(-5., 0., 0., 45., 0.);
        shelf[3].x = -0.5;
        let mesh = patches(&[shelf, rectangle(0., 10., -10., 55., 2.)]);
        let frame = Rigid::from_rotation_translation(DQuat::IDENTITY, Point3::ZERO).unwrap();
        let chart = PlaneChart::new(frame);
        let geometry = Floors::new(&mesh, frame.inverse());
        let options = OffsetOptions::default();
        for corner in [0.0, 1.0] {
            let shape = if corner == 0.0 {
                CutterShape::Flat { diameter: 6.0 }
            } else {
                CutterShape::Bull {
                    diameter: 6.0,
                    corner_radius: corner,
                }
            };
            let cutter = Cutter::new(shape, 10.).unwrap();
            let ctx = PatternCtx {
                op: &OpId("taper".into()),
                chart: &chart,
                region: None,
                cutter: &cutter,
                tolerance: &ToleranceBudget::finishing(),
                stock: None,
                depth: 0.0,
                cancellation: &Default::default(),
            };
            let level = geometry
                .levels(
                    ctx.op,
                    ctx.cancellation,
                    ctx.tolerance.total(),
                    &Target::WholePart,
                    Some(0.),
                )
                .unwrap()
                .remove(0);
            let areas = geometry
                .regions(
                    &ctx,
                    &level,
                    0.,
                    corner,
                    0.15,
                    FloorOpeningMode::Keep,
                    3.15,
                    options,
                )
                .unwrap();
            assert_eq!(areas.len(), 2);
            assert!(areas[0].1.is_some() && areas[1].1.is_none());
            assert_eq!(areas[1].0.components().len(), 1);
            let pattern = FloorFinish::new(FloorOptions {
                stepover_mm: 0.9,
                wall_allowance_mm: 0.15,
                floor_allowance_mm: 0.,
                pattern: FloorPattern::Parallel {
                    angle_rad: None,
                    zigzag: false,
                },
                boundary_cleanup: false,
                direction: FloorDirection::Climb,
                detect_z: None,
                opening_mode: FloorOpeningMode::Keep,
            });
            let mut passes = Vec::new();
            for (centres, run_out) in areas {
                pattern
                    .fill(
                        &PatternCtx {
                            region: Some(&centres),
                            ..ctx
                        },
                        &centres,
                        run_out.as_ref(),
                        options,
                        &mut passes,
                    )
                    .unwrap();
            }
            let rows: Vec<_> = passes
                .iter()
                .flat_map(|pass| {
                    let Pass::Chart { path, .. } = pass else {
                        panic!()
                    };
                    &path.segments
                })
                .collect();
            for row in &rows {
                for point in [row.from(), row.to()] {
                    assert!(point.x <= -3.15, "wall allowance at {point:?}");
                    assert!(
                        point.y >= -3.151 && point.y <= 48.151,
                        "run-out at {point:?}"
                    );
                }
            }
            // Both the broad end and the stretch narrower than the cutter
            // radius must see actual strokes within flat-bottom reach.
            for y in 1..45 {
                let y = f64::from(y);
                let x = -(corner + 0.3);
                if x > -5. + 0.1 * y {
                    let point = Point2::new(x, y);
                    assert!(
                        rows.iter()
                            .any(|row| row.closest_point(point).distance(point) < 3. - corner),
                        "missed {point:?} with corner {corner}: {rows:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn outside_lip_allows_overhang_but_a_closed_channel_does_not() {
        // The selected floor is 1.2 mm wide with a wall to its right.
        // A 6 mm cutter must run with its centre outside the left edge.
        let frame = Rigid::from_rotation_translation(DQuat::IDENTITY, Point3::ZERO).unwrap();
        let chart = PlaneChart::new(frame);
        let cutter = Cutter::new(CutterShape::Flat { diameter: 6.0 }, 10.0).unwrap();
        let ctx = PatternCtx {
            op: &OpId("lip".into()),
            chart: &chart,
            region: None,
            cutter: &cutter,
            tolerance: &ToleranceBudget::finishing(),
            stock: None,
            depth: 0.0,
            cancellation: &Default::default(),
        };
        for (closed, separate) in [(false, false), (false, true), (true, false), (true, true)] {
            let mut faces = vec![
                rectangle(0., 1.2, 0., 10., 0.),
                rectangle(1.2, 10., -10., 20., 2.),
            ];
            if closed {
                faces.extend([
                    rectangle(-10., 0., -10., 20., 2.),
                    rectangle(0., 1.2, -10., 0., 2.),
                    rectangle(0., 1.2, 10., 20., 2.),
                ]);
            }
            if separate {
                faces.push(rectangle(30., 50., 0., 10., 0.));
            }
            let mesh = patches(&faces);
            let geometry = Floors::new(&mesh, frame.inverse());
            let level = geometry
                .levels(
                    ctx.op,
                    ctx.cancellation,
                    ctx.tolerance.total(),
                    &Target::WholePart,
                    Some(0.),
                )
                .unwrap()
                .remove(0);
            let areas = geometry
                .regions(
                    &ctx,
                    &level,
                    0.,
                    0.,
                    0.15,
                    FloorOpeningMode::Keep,
                    3.15,
                    OffsetOptions::default(),
                )
                .unwrap();
            assert_eq!(areas.len(), usize::from(separate) + usize::from(!closed));
            if separate {
                let centres = &areas[0].0;
                assert!(centres.signed_clearance(Point2::new(30.01, 5.)) > 0.);
                assert!(centres.signed_clearance(Point2::new(29.99, 5.)) < 0.);
            }
            if !closed {
                let (centres, run_out) = areas.last().unwrap();
                assert!(run_out.is_none());
                assert!(centres.signed_clearance(Point2::new(-2., 5.)) > 0.);
                assert!(centres.signed_clearance(Point2::new(-1.949, 5.)) < 0.);
                assert!(centres.signed_clearance(Point2::new(-1.951, 5.)) > 0.);
                assert!((centres.bounds().min.x + 3.).abs() < 0.001);
            }
        }
    }

    #[test]
    fn overhang_uses_flat_contact_beside_a_wall_and_honours_explicit_bridges() {
        // The right side of the 4 mm opening is only 0.5 mm from a
        // raised wall. The centre can fit over the opening if allowed.
        let mesh = patches(&[
            rectangle(0., 8., 0., 20., 0.),
            rectangle(8., 12., 0., 8., 0.),
            rectangle(8., 12., 12., 20., 0.),
            rectangle(12., 12.5, 0., 20., 0.),
            rectangle(12.5, 20., -5., 25., 2.),
        ]);
        let frame = Rigid::from_rotation_translation(DQuat::IDENTITY, Point3::ZERO).unwrap();
        let chart = PlaneChart::new(frame);
        let cutter = Cutter::new(CutterShape::Flat { diameter: 2. }, 3.).unwrap();
        let ctx = PatternCtx {
            op: &OpId("shelf-hole".into()),
            chart: &chart,
            region: None,
            cutter: &cutter,
            tolerance: &ToleranceBudget::finishing(),
            stock: None,
            depth: 0.,
            cancellation: &Default::default(),
        };
        let geometry = Floors::new(&mesh, frame.inverse());
        // A half-millimetre land beside a wall needs the centre inside
        // the opening. No centre over the middle could touch this floor.
        let level = geometry
            .levels(
                ctx.op,
                ctx.cancellation,
                ctx.tolerance.total(),
                &Target::WholePart,
                Some(0.),
            )
            .unwrap()
            .remove(0);
        for (shape, corner) in [
            (CutterShape::Flat { diameter: 2. }, 0.),
            (
                CutterShape::Bull {
                    diameter: 2.,
                    corner_radius: 0.3,
                },
                0.3,
            ),
        ] {
            let tool = Cutter::new(shape, 3.).unwrap();
            let ctx = PatternCtx {
                cutter: &tool,
                ..ctx
            };
            let areas = geometry
                .regions(
                    &ctx,
                    &level,
                    0.,
                    corner,
                    0.,
                    FloorOpeningMode::Overhang,
                    1.,
                    OffsetOptions::default(),
                )
                .unwrap();
            let allowed = |x| {
                areas
                    .iter()
                    .any(|(region, _)| region.signed_clearance(Point2::new(x, 10.)) > 0.)
            };
            assert!(allowed(11.4));
            assert!(!allowed(11.6), "the side must clear the wall");
            assert_eq!(allowed(11.15), corner == 0., "only flat contact counts");
            assert!(!allowed(10.));
            assert!(
                areas
                    .iter()
                    .filter_map(|(_, e)| e.as_ref())
                    .all(|r| r.signed_clearance(Point2::new(10., 10.)) < 0.)
            );
        }
        for fill in [0., 3.9, 4., 5.] {
            let areas = geometry
                .regions(
                    &ctx,
                    &level,
                    0.,
                    0.,
                    0.,
                    FloorOpeningMode::Over { max_width_mm: fill },
                    1.,
                    OffsetOptions::default(),
                )
                .unwrap();
            let in_opening = Point2::new(11.4, 10.);
            assert_eq!(
                areas
                    .iter()
                    .any(|(centres, _)| centres.signed_clearance(in_opening) > 0.),
                fill >= 4.
            );
            assert_eq!(
                areas
                    .iter()
                    .filter_map(|(_, extension)| extension.as_ref())
                    .any(|extension| extension.signed_clearance(Point2::new(11.4, 8.5)) > 0.),
                fill >= 4.
            );
        }
    }

    #[test]
    fn a_partial_insert_only_blocks_the_affected_side_of_an_opening() {
        let frame = Rigid::from_rotation_translation(DQuat::IDENTITY, Point3::ZERO).unwrap();
        let chart = PlaneChart::new(frame);
        let cutter = Cutter::new(CutterShape::Flat { diameter: 4. }, 8.).unwrap();
        let ctx = PatternCtx {
            op: &OpId("partial-insert".into()),
            chart: &chart,
            region: None,
            cutter: &cutter,
            tolerance: &ToleranceBudget::finishing(),
            stock: None,
            depth: 0.,
            cancellation: &Default::default(),
        };
        for z in [-1., 0., 1.] {
            let mesh = patches(&[
                rectangle(0., 6., 0., 20., 0.),
                rectangle(18., 24., 0., 20., 0.),
                rectangle(6., 18., 0., 5., 0.),
                rectangle(6., 18., 15., 20., 0.),
                rectangle(7., 12., 6., 14., z),
            ]);
            let geometry = Floors::new(&mesh, frame.inverse());
            let level = geometry
                .levels(
                    ctx.op,
                    ctx.cancellation,
                    ctx.tolerance.total(),
                    &Target::Faces((0..4).map(FaceId).collect()),
                    None,
                )
                .unwrap()
                .remove(0);
            let reachable = |mode| {
                let areas = geometry
                    .regions(&ctx, &level, 0., 0., 0., mode, 0., OffsetOptions::default())
                    .unwrap();
                move |x| {
                    areas
                        .iter()
                        .any(|(a, _)| a.signed_clearance(Point2::new(x, 10.)) > 0.)
                }
            };
            let reaches = reachable(FloorOpeningMode::Overhang);
            assert!(reaches(16.6), "opposite rim at {z}");
            assert!(!reaches(14.), "no contact with selected floor at {z}");
            assert_eq!(reaches(7.5), z < 0., "unselected insert at {z}");
            assert_eq!(reaches(6.4), z <= 0., "side clearance at {z}");
            // An explicit bridge promises a clear route over the entire mouth.
            let bridge = reachable(FloorOpeningMode::Over { max_width_mm: 12. });
            assert_eq!(bridge(16.6), z < 0.);
        }
    }

    #[test]
    fn indexed_annular_lands_accept_useful_centres_without_filling_large_voids() {
        // Two polygonal rims on a translated, inclined plane. Both lands are
        // narrower than the tool radius, so an ordinary centre on either
        // land would hit its raised outer wall. Only the smaller hole can
        // be completely spanned by this cutter's flat.
        let frame = Rigid::from_rotation_translation(
            DQuat::from_rotation_x(0.73),
            Point3::new(7., -3., 15.),
        )
        .unwrap();
        let chart = PlaneChart::new(frame);
        let cutter = Cutter::new(CutterShape::Flat { diameter: 6. }, 4.).unwrap();
        let ctx = PatternCtx {
            op: &OpId("annular-land".into()),
            chart: &chart,
            region: None,
            cutter: &cutter,
            tolerance: &ToleranceBudget::finishing(),
            stock: None,
            depth: 0.,
            cancellation: &Default::default(),
        };
        let mut faces = vec![];
        let rings = [(-12., 2.25), (11., 6.25)];
        for (x, radius) in rings {
            for i in 0..64 {
                let point = |index: i32, r: f64, z| {
                    let (sin, cos) =
                        chipwise_trig::sin_cos(f64::from(index % 64) * std::f64::consts::TAU / 64.);
                    frame
                        .apply_point(PointIn::new(Point3::new(x + r * cos, r * sin, z)))
                        .into_inner()
                };
                for (inner, outer, z) in
                    [(radius, radius + 1.5, 0.), (radius + 1.5, radius + 3., 2.)]
                {
                    faces.push([
                        point(i, inner, z),
                        point(i, outer, z),
                        point(i + 1, outer, z),
                        point(i + 1, inner, z),
                    ]);
                }
            }
        }
        let mesh = patches(&faces);
        let geometry = Floors::new(&mesh, frame.inverse());
        let level = geometry
            .levels(
                ctx.op,
                ctx.cancellation,
                ctx.tolerance.total(),
                &Target::WholePart,
                Some(0.),
            )
            .unwrap()
            .remove(0);
        let regions = |mode| {
            geometry
                .regions(
                    &ctx,
                    &level,
                    0.,
                    0.,
                    0.1,
                    mode,
                    0.,
                    super::super::outline_options(ctx.tolerance),
                )
                .unwrap()
        };
        assert!(regions(FloorOpeningMode::Keep).is_empty());
        let areas = regions(FloorOpeningMode::default());
        for (x, r) in rings {
            let allowed = |dx| {
                areas
                    .iter()
                    .any(|(region, _)| region.signed_clearance(Point2::new(x + dx, 0.)) > 0.)
            };
            assert!(allowed(r - 2.0));
            assert!(
                !allowed(r - 1.55),
                "wall leave applies to overhanging centres"
            );
            assert_eq!(allowed(0.), r < 3.);
        }
    }

    #[test]
    fn cut_over_holes_fills_openings_but_still_avoids_material_above() {
        // A 20 mm square flat with a 4 mm square opening in the middle.
        let ring = vec![
            Point3::new(0.0, 0.0, 0.0),
            Point3::new(20.0, 0.0, 0.0),
            Point3::new(20.0, 20.0, 0.0),
            Point3::new(0.0, 20.0, 0.0),
            Point3::new(8.0, 8.0, 0.0),
            Point3::new(12.0, 8.0, 0.0),
            Point3::new(12.0, 12.0, 0.0),
            Point3::new(8.0, 12.0, 0.0),
        ];
        let ring_triangles = vec![
            [0, 1, 5],
            [0, 5, 4],
            [1, 2, 6],
            [1, 6, 5],
            [2, 3, 7],
            [2, 7, 6],
            [3, 0, 4],
            [3, 4, 7],
        ];
        let mesh = |insert_height: Option<f64>| {
            let mut vertices = ring.clone();
            let mut triangles = ring_triangles.clone();
            let mut face_of = vec![FaceId(1); triangles.len()];
            let mut faces = vec![FaceId(1)];
            if let Some(z) = insert_height {
                vertices.extend([
                    Point3::new(8.0, 8.0, z),
                    Point3::new(12.0, 8.0, z),
                    Point3::new(12.0, 12.0, z),
                    Point3::new(8.0, 12.0, z),
                ]);
                triangles.extend([[8, 9, 10], [8, 10, 11]]);
                face_of.extend([FaceId(2), FaceId(2)]);
                faces.push(FaceId(2));
            }
            TriMesh::new(
                vertices,
                triangles,
                face_of,
                faces
                    .into_iter()
                    .map(|id| FaceInfo {
                        id,
                        hint: SurfaceHint::Freeform,
                    })
                    .collect(),
                Default::default(),
            )
            .unwrap()
        };
        let frame = Rigid::from_rotation_translation(DQuat::IDENTITY, Point3::ZERO).unwrap();
        let chart = PlaneChart::new(frame);
        let cutter = Cutter::new(CutterShape::Flat { diameter: 2.0 }, 3.0).unwrap();
        let budget = ToleranceBudget::finishing();
        let ctx = PatternCtx {
            op: &OpId("test-floor-holes".into()),
            chart: &chart,
            region: None,
            cutter: &cutter,
            tolerance: &budget,
            stock: None,
            depth: 0.0,
            cancellation: &Default::default(),
        };
        let centre = Point2::new(10.0, 10.0);
        // An unselected coplanar face leaves a hole in the target only.
        for (insert, fill, open) in [
            (None, 0.0, false),
            (None, 4.0, true),
            (None, 3.99, false),
            (Some(-2.0), 4.0, true),
            (Some(0.0), 10.0, false),
            (Some(5.0), 10.0, false),
        ] {
            let mesh = mesh(insert);
            let geometry = Floors::new(&mesh, frame.inverse());
            let level = geometry
                .levels(
                    ctx.op,
                    ctx.cancellation,
                    ctx.tolerance.total(),
                    &Target::Faces(vec![FaceId(1)]),
                    None,
                )
                .unwrap()
                .remove(0);
            // Check the mouth itself. The later cutter shadow can hide an
            // erroneous cap over a boss but cannot undo its coverage demand.
            let options = OffsetOptions::default();
            let outline = geometry.outline(&level.triangles, options).unwrap();
            let edge = Point2::new(8.5, 10.);
            let overhang = geometry
                .regions(
                    &ctx,
                    &level,
                    0.,
                    0.,
                    0.,
                    FloorOpeningMode::Overhang,
                    0.,
                    options,
                )
                .unwrap();
            assert_eq!(
                overhang
                    .iter()
                    .any(|(region, _)| region.signed_clearance(edge) > 0.),
                insert.is_none_or(|z| z < 0.),
                "coplanar and raised material are not voids: {insert:?}",
            );
            assert!(
                overhang
                    .iter()
                    .all(|(region, _)| region.signed_clearance(centre) < 0.)
            );
            let caps =
                super::super::openings::caps(&geometry, &level, &outline, Some(fill), options)
                    .unwrap();
            assert_eq!(
                caps.len(),
                usize::from(open),
                "insert {insert:?}, fill {fill}"
            );
            let region = geometry
                .regions(
                    &ctx,
                    &level,
                    0.0,
                    0.0,
                    0.0,
                    FloorOpeningMode::Over { max_width_mm: fill },
                    0.0,
                    OffsetOptions::default(),
                )
                .unwrap()
                .remove(0)
                .0;
            assert_eq!(
                region.signed_clearance(centre) > 0.0,
                open,
                "insert {insert:?}, fill {fill}"
            );
            assert!(region.signed_clearance(Point2::new(4.0, 10.0)) > 0.0);
            if open {
                assert!(region.components().iter().all(|c| c.holes.is_empty()));
            }
            let source = super::super::FloorResolution::resolve(
                &mesh,
                frame,
                budget.total(),
                &Target::Faces(vec![FaceId(1)]),
                None,
                0.0,
                ctx.op,
                ctx.cancellation,
            )
            .unwrap();
            let added = source
                .opening_floor_faces(
                    fill,
                    None,
                    &budget,
                    ctx.op,
                    ctx.cancellation,
                    |_, _| unreachable!(),
                )
                .unwrap();
            assert_eq!(added.contains(&FaceId(2)), open && insert == Some(-2.0));
        }
    }

    #[test]
    fn a_boss_and_a_recess_on_one_floor_have_independent_mouths() {
        let budget = ToleranceBudget::finishing();
        let op = OpId("mixed-mouths".into());
        let target = Target::Faces((0..5).map(FaceId).collect());
        let frame = Rigid::from_rotation_translation(DQuat::IDENTITY, Point3::ZERO).unwrap();
        let cancellation = CancellationToken::default();
        // Both 4 mm squares fit the width limit. The left is a raised boss.
        // At the right, a slope reaches rim height at x=12 or x=13. Only
        // the latter projects above the mouth, blocking the lower floor.
        for (crossing, open) in [(12., true), (13., false)] {
            let mut slope = rectangle(crossing - 1., crossing + 1., 5., 7., -1.);
            slope[0].z = 1.;
            slope[3].z = 1.;
            let mesh = patches(&[
                rectangle(0., 20., 0., 4., 0.),
                rectangle(0., 20., 8., 12., 0.),
                rectangle(0., 4., 4., 8., 0.),
                rectangle(8., 12., 4., 8., 0.),
                rectangle(16., 20., 4., 8., 0.),
                rectangle(4., 8., 4., 8., 3.),
                rectangle(12., 16., 4., 8., -2.),
                slope,
            ]);
            let source = super::super::FloorResolution::resolve(
                &mesh,
                frame,
                budget.total(),
                &target,
                None,
                0.,
                &op,
                &cancellation,
            )
            .unwrap();
            let added = source
                .opening_floor_faces(4., None, &budget, &op, &cancellation, |_, _| unreachable!())
                .unwrap();
            assert_eq!(added.contains(&FaceId(6)), open, "crossing {crossing}");
        }
    }

    #[test]
    fn cut_over_holes_leaves_an_open_notch_uncapped() {
        // A 2 mm slot runs in from the front edge: the 2 mm cutter spans it.
        let rect = |x0: f64, x1: f64, y0: f64, y1: f64| {
            [
                Point3::new(x0, y0, 0.0),
                Point3::new(x1, y0, 0.0),
                Point3::new(x1, y1, 0.0),
                Point3::new(x0, y1, 0.0),
            ]
        };
        let vertices = [
            rect(0.0, 9.0, 0.0, 20.0),
            rect(11.0, 20.0, 0.0, 20.0),
            rect(9.0, 11.0, 10.0, 20.0),
        ]
        .concat();
        let triangles = (0..3u32)
            .flat_map(|r| [[4 * r, 4 * r + 1, 4 * r + 2], [4 * r, 4 * r + 2, 4 * r + 3]])
            .collect();
        let mesh = TriMesh::new(
            vertices,
            triangles,
            vec![FaceId(1); 6],
            vec![FaceInfo {
                id: FaceId(1),
                hint: SurfaceHint::Freeform,
            }],
            Default::default(),
        )
        .unwrap();
        let frame = Rigid::from_rotation_translation(DQuat::IDENTITY, Point3::ZERO).unwrap();
        let chart = PlaneChart::new(frame);
        let cutter = Cutter::new(CutterShape::Flat { diameter: 2.0 }, 3.0).unwrap();
        let budget = ToleranceBudget::finishing();
        let ctx = PatternCtx {
            op: &OpId("test-floor-notch".into()),
            chart: &chart,
            region: None,
            cutter: &cutter,
            tolerance: &budget,
            stock: None,
            depth: 0.0,
            cancellation: &Default::default(),
        };
        let geometry = Floors::new(&mesh, frame.inverse());
        for fill in [0.0, 10.0] {
            let level = geometry
                .levels(
                    ctx.op,
                    ctx.cancellation,
                    ctx.tolerance.total(),
                    &Target::Faces(vec![FaceId(1)]),
                    None,
                )
                .unwrap()
                .remove(0);
            let region = geometry
                .regions(
                    &ctx,
                    &level,
                    0.0,
                    0.0,
                    0.0,
                    FloorOpeningMode::Over { max_width_mm: fill },
                    0.0,
                    OffsetOptions::default(),
                )
                .unwrap()
                .remove(0)
                .0;
            assert!(region.signed_clearance(Point2::new(10.0, 5.0)) < 0.0);
            assert!(region.signed_clearance(Point2::new(-0.01, -0.01)) < 0.0);
        }
    }
}
