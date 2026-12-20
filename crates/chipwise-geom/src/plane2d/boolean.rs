// SPDX-License-Identifier: MIT
// Copyright (c) 2026 camlib contributors
// Ported from camlib src/planar.rs at d05c0df. See LICENSE.camlib.md.

use super::{Approximation, Contour2, OffsetOptions, Plane2dError, Region2, Result, kernel};
use crate::{Aabb2, Point2};
use cavalier_contours::polyline::{self, *};
use clipper2_rust::{
    ClipType, Clipper64, ClipperOffset, EndType, FillRule, JoinType, Path64, Paths64, Point64,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

mod difference;

/// Operation on filled regions.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BooleanOp {
    /// In either operand.
    Union,
    /// In both operands.
    Intersection,
    /// In the left operand and outside the right operand.
    Difference,
    /// In exactly one operand.
    Xor,
}

/// Canonical result of a Boolean with accumulated approximation.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Boolean2 {
    /// Filled result.
    pub region: Region2,
    /// Approximation of its boundary.
    pub approximation: Approximation,
}

impl Region2 {
    /// Builds the filled union of projected triangles, regardless of winding.
    ///
    /// Triangles are snapped to a grid of one eighth of the construction
    /// tolerance (at least 0.00000001 mm). Degeneracies at that resolution
    /// contribute no area. The reported approximation includes the grid and
    /// any construction cleanup. A bounded outward offset can resolve touching
    /// or crossing rings after quantization. If the repaired rings still fail
    /// topology checks, retry on finer grids to resolve projection seams.
    pub fn union_triangles(triangles: &[[Point2; 3]], options: OffsetOptions) -> Result<Self> {
        Self::union_triangle_paths(triangles, options, false)
    }

    /// Builds a filled projected union, cancelling opposing snapped edges
    /// before clipping. Triangulations with the
    /// same snapped boundary and winding produce the same clipping input.
    /// Overlapping coverage is retained with its winding multiplicity.
    pub fn union_mesh_triangles(triangles: &[[Point2; 3]], options: OffsetOptions) -> Result<Self> {
        Self::union_triangle_paths(triangles, options, true)
    }

    fn union_triangle_paths(
        triangles: &[[Point2; 3]],
        options: OffsetOptions,
        cancel_shared_edges: bool,
    ) -> Result<Self> {
        let tolerance = options.checked_tolerance()?;
        let minimum_grid = kernel::INTEGER_GRID_FLOOR_MM;
        let mut grid = (tolerance / 8.0).max(minimum_grid);
        for _ in 0..2 {
            match triangle_union_on_grid(triangles, grid, 4.0 * grid, cancel_shared_edges) {
                Err(Plane2dError::Topology(_)) if grid > minimum_grid => {
                    grid = (grid / 2.0).max(minimum_grid);
                }
                result => return result,
            }
        }
        triangle_union_on_grid(triangles, grid, 4.0 * grid, cancel_shared_edges)
    }

    /// Combines two regions and reports any chord, grid and cleanup approximation.
    pub fn boolean(
        &self,
        other: &Self,
        operation: BooleanOp,
        options: OffsetOptions,
    ) -> Result<Boolean2> {
        let tol = options.checked_tolerance()?;
        let left_empty = self.components().is_empty();
        let right_empty = other.components().is_empty();
        let left_bounds = self.bounds();
        let right_bounds = other.bounds();
        let bounds = left_bounds.union(&right_bounds);
        let origin = kernel::origin(bounds);
        let approximation = self.approximation().max(other.approximation());
        let region = if left_empty || right_empty {
            match operation {
                BooleanOp::Union | BooleanOp::Xor if left_empty => other.clone(),
                BooleanOp::Union | BooleanOp::Xor => self.clone(),
                BooleanOp::Difference if !left_empty => self.clone(),
                _ => Self::default(),
            }
        } else if operation == BooleanOp::Union
            && !left_bounds
                .expanded(tol + self.approximation().total_error_mm())
                .intersects(&right_bounds.expanded(other.approximation().total_error_mm()))
        {
            // Preserve component geometry when a chart axis separates the operands.
            let mut region = Self::from_contours(
                self.contours().chain(other.contours()).cloned().collect(),
                tol,
            )?;
            region.approximation = region.approximation().max(approximation);
            region
        } else {
            let epsilon = kernel::epsilon(tol, bounds)?;
            let curved = self.has_arcs() || other.has_arcs();
            let simple = |r: &Self| r.components().len() == 1 && r.components()[0].holes.is_empty();
            let analytic = if curved && simple(self) && simple(other) {
                kernel::analytic(|| {
                    let a = kernel::pline(&self.components()[0].outer, origin, epsilon)?;
                    let b = kernel::pline(&other.components()[0].outer, origin, epsilon)?;
                    let loops = single(&a, &b, operation, epsilon)?;
                    let mut approximation = approximation;
                    approximation.normalization_error_mm += loops.coincidence_error;
                    kernel::finish(
                        kernel::group_loops(loops.positive, loops.negative, origin)?,
                        tol,
                        approximation,
                    )
                })
                .ok()
                .filter(|result| {
                    operation != BooleanOp::Union
                        || [self, other].iter().all(|operand| {
                            union_covers(result, &operand.components()[0].outer, tol)
                        })
                })
            } else if curved && operation == BooleanOp::Difference {
                kernel::analytic(|| {
                    difference::analytic(self, other, origin, tol, epsilon, approximation)
                        .ok_or(Plane2dError::Kernel("sparse separation guard declined"))
                })
                .ok()
            } else {
                None
            };
            match analytic {
                Some(region) => region,
                None => integer_boolean(self, other, operation, origin, tol, approximation)?,
            }
        };
        Ok(Boolean2 {
            approximation: region.approximation(),
            region,
        })
    }
}

// Nearly coincident runs can leave a well-formed but incomplete or empty
// set of analytic loops. A union must cover each simple input. Check its
// area and sample its boundary, allowing a construction-width strip.
fn union_covers(result: &Region2, source: &Contour2, tol: f64) -> bool {
    let bounds = result.bounds().expanded(tol);
    let input = source.bounds();
    !result.components().is_empty()
        && bounds.contains_point(input.min)
        && bounds.contains_point(input.max)
        && result.area() + tol * source.length() >= source.signed_area()
        && source.segments().iter().all(|segment| {
            [segment.from(), segment.point_at(0.5)]
                .into_iter()
                .all(|point| result.signed_clearance(point) >= -tol)
        })
}

fn projected_region(
    paths: &[Path64],
    origin: Point2,
    grid: f64,
    approximation: Approximation,
) -> Result<Region2> {
    // Keep valid short edges from projection. The later cutter offset can
    // erase small holes and seams with its own error accounting. In
    // particular, collapsing them here can invalidate an entire input loop.
    let contour_tolerance = grid * 0.5;
    let contours = paths
        .iter()
        .map(|path| {
            let vertices: Vec<_> = path
                .iter()
                .map(|p| {
                    let at = origin + grid * Point2::new(p.x as f64, p.y as f64);
                    [at.x, at.y, 0.0]
                })
                .collect();
            Contour2::from_bulges(&vertices, true, contour_tolerance)
        })
        .collect::<Result<_>>()?;
    let mut region = Region2::from_contours(contours, contour_tolerance)?;
    region.approximation = region.approximation.max(approximation);
    Ok(region)
}

#[derive(Default)]
struct OutputLoops {
    positive: Vec<Polyline<f64>>,
    negative: Vec<Polyline<f64>>,
    coincidence_error: f64,
}

impl OutputLoops {
    fn extend(&mut self, other: Self) {
        self.positive.extend(other.positive);
        self.negative.extend(other.negative);
        self.coincidence_error = self.coincidence_error.max(other.coincidence_error);
    }
}

fn single(
    a: &Polyline<f64>,
    b: &Polyline<f64>,
    op: BooleanOp,
    epsilon: f64,
) -> Result<OutputLoops> {
    let operation = match op {
        BooleanOp::Union => polyline::BooleanOp::Or,
        BooleanOp::Intersection => polyline::BooleanOp::And,
        BooleanOp::Difference => polyline::BooleanOp::Not,
        BooleanOp::Xor => polyline::BooleanOp::Xor,
    };
    let result = a.boolean_opt(
        b,
        operation,
        &PlineBooleanOptions {
            pos_equal_eps: epsilon,
            ..Default::default()
        },
    );
    if matches!(result.result_info, BooleanResultInfo::InvalidInput) {
        return Err(Plane2dError::Kernel("analytic boolean rejected operands"));
    }
    // Cavalier recognizes coincident boundaries using a fuzzy comparison,
    // including almost-identical circles that can lose a very thin crescent.
    let coincidence_error = if matches!(result.result_info, BooleanResultInfo::Overlapping)
        && !a.iter_vertexes().eq(b.iter_vertexes())
    {
        4.0 * epsilon
    } else {
        0.0
    };
    Ok(OutputLoops {
        positive: result.pos_plines.into_iter().map(|p| p.pline).collect(),
        negative: result.neg_plines.into_iter().map(|p| p.pline).collect(),
        coincidence_error,
    })
}

fn integer_boolean(
    a: &Region2,
    b: &Region2,
    operation: BooleanOp,
    origin: Point2,
    tol: f64,
    mut approximation: Approximation,
) -> Result<Region2> {
    let chord = if a.has_arcs() || b.has_arcs() {
        tol / 8.0
    } else {
        0.0
    };
    let grid = (tol / 128.0).max(kernel::INTEGER_GRID_FLOOR_MM);
    let mut clipper = Clipper64::new();
    let paths = |region| {
        kernel::integer_paths(region, origin, grid, chord, kernel::IntegerPathUse::Boolean)
    };
    clipper.add_subject(&paths(a)?);
    clipper.add_clip(&paths(b)?);
    let op = match operation {
        BooleanOp::Union => ClipType::Union,
        BooleanOp::Intersection => ClipType::Intersection,
        BooleanOp::Difference => ClipType::Difference,
        BooleanOp::Xor => ClipType::Xor,
    };
    let mut closed = Vec::new();
    if !clipper.execute(op, FillRule::NonZero, &mut closed, None) {
        return Err(Plane2dError::Kernel("integer boolean failed"));
    }
    approximation.chord_error_mm += chord;
    approximation.quantization_grid_mm += grid;
    kernel::integer_result(closed, origin, grid, tol, approximation)
}

pub(super) fn quantized_triangle_union(
    triangles: &[[Point2; 3]],
    grid: f64,
    repair_mm: f64,
) -> Result<Region2> {
    triangle_union_on_grid(triangles, grid, repair_mm, false)
}

fn triangle_union_on_grid(
    triangles: &[[Point2; 3]],
    grid: f64,
    repair_mm: f64,
    cancel_shared_edges: bool,
) -> Result<Region2> {
    let mut bounds = Aabb2::empty();
    for &point in triangles.iter().flatten() {
        if !point.is_finite() {
            return Err(Plane2dError::Resolution("non-finite projected triangle"));
        }
        bounds.include_point(point);
    }
    let origin = kernel::origin(bounds);
    let mut paths = Vec::with_capacity(triangles.len());
    for &[a, b, c] in triangles {
        let coordinate = |point| kernel::integer_coordinate(point, origin, grid);
        let mut points = [coordinate(a)?, coordinate(b)?, coordinate(c)?];
        let [a, b, c] = points;
        let area = i128::from(b.x - a.x) * i128::from(c.y - a.y)
            - i128::from(b.y - a.y) * i128::from(c.x - a.x);
        if area == 0 {
            continue;
        }
        if area < 0 {
            points.swap(1, 2);
        }
        paths.push(points.to_vec());
    }
    if paths.is_empty() {
        return Ok(Region2::default());
    }
    let paths = if cancel_shared_edges {
        paths_from_triangle_edges(&paths)?
    } else {
        paths
    };
    let mut clipper = Clipper64::new();
    clipper.add_subject(&paths);
    let mut union = Vec::new();
    if !clipper.execute(ClipType::Union, FillRule::NonZero, &mut union, None) {
        return Err(Plane2dError::Kernel("projected triangle union failed"));
    }
    let approximation = Approximation {
        quantization_grid_mm: grid,
        ..Approximation::default()
    };
    match projected_region(&union, origin, grid, approximation) {
        Ok(region) => Ok(region),
        Err(Plane2dError::Topology(_)) => {
            // A pinched hole or an almost coincident clipped edge can
            // produce a zero-width contact in the integer arrangement.
            // Grow the covered set so the repair does not create extra
            // machinable space beside the protected facets.
            let increment = repair_mm / grid;
            let mut offset = ClipperOffset::new(2.0, 0.25, false, false);
            offset.add_paths(&union, JoinType::Round, EndType::Polygon);
            let mut healed = Vec::new();
            offset.execute(increment, &mut healed);
            if offset.error_code() != 0 || healed.is_empty() {
                return Err(Plane2dError::Kernel("projected triangle repair failed"));
            }
            projected_region(
                &healed,
                origin,
                grid,
                Approximation {
                    normalization_error_mm: repair_mm,
                    quantization_grid_mm: 2.0 * grid,
                    ..Approximation::default()
                },
            )
        }
        Err(error) => Err(error),
    }
}

// Under NonZero fill, a point's winding is the sum of each directed edge's
// crossings. Opposite edges cancel and repeated edges still contribute their
// full multiplicity. Reassembling the remaining balanced graph into closed
// walks preserves those crossings, including at vertices where loops touch.
fn paths_from_triangle_edges(triangles: &[Path64]) -> Result<Paths64> {
    type Vertex = [i64; 2];
    type Edge = (Vertex, Vertex);

    let mut signed = BTreeMap::<Edge, isize>::new();
    for triangle in triangles {
        for (a, b) in triangle.iter().zip(triangle.iter().cycle().skip(1)) {
            let a = [a.x, a.y];
            let b = [b.x, b.y];
            let (edge, step) = if a < b { ((a, b), 1) } else { ((b, a), -1) };
            *signed.entry(edge).or_default() += step;
        }
    }

    let mut outgoing = BTreeMap::<Edge, usize>::new();
    for ((a, b), count) in signed {
        if count != 0 {
            let edge = if count > 0 { (a, b) } else { (b, a) };
            outgoing.insert(edge, count.unsigned_abs());
        }
    }

    let mut paths = Paths64::new();
    while let Some((&(start, _), _)) = outgoing.first_key_value() {
        let mut path = Path64::new();
        let mut at = start;
        loop {
            path.push(Point64::new(at[0], at[1]));
            let edge = outgoing
                .range((at, [i64::MIN; 2])..=(at, [i64::MAX; 2]))
                .next()
                .map(|(&edge, _)| edge)
                .ok_or(Plane2dError::Kernel("projected triangle boundary is open"))?;
            let count = outgoing
                .get_mut(&edge)
                .expect("edge belongs to the boundary");
            *count -= 1;
            if *count == 0 {
                outgoing.remove(&edge);
            }
            at = edge.1;
            if at == start {
                break;
            }
        }
        paths.push(path);
    }
    Ok(paths)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Containment;

    #[test]
    fn panel_diagonal_cannot_move_an_intersection_with_another_projection() {
        // A quadrilateral panel overlaps a shallow projected band. The
        // panel's two tessellations cover the same polygon, but delivering
        // their interior diagonals to the integer clipper changes the
        // rounding of an intersection on the outer boundary.
        let point = |[x, y]: [i32; 2]| Point2::new(f64::from(x), f64::from(y)) / 1000.0;
        let [a, b, c, d, e, f, g] = [
            [0, 0],
            [216, -590],
            [659, -256],
            [555, 30],
            [-4, 12],
            [9, -24],
            [211, -578],
        ]
        .map(point);
        // Common triangles fix the snap origin independently of the diagonal.
        let common = [
            [e, a, f],
            [a, f, b],
            [f, g, b],
            [[-1000, -1000], [-999, -1000], [-1000, -999]].map(point),
            [[1000, 1000], [999, 1000], [1000, 999]].map(point),
        ];
        let union = |panel: [[Point2; 3]; 2]| {
            let triangles: Vec<_> = panel.into_iter().chain(common).collect();
            Region2::union_mesh_triangles(
                &triangles,
                OffsetOptions {
                    tolerance_mm: 0.008,
                },
            )
            .unwrap()
        };
        assert_eq!(union([[a, b, c], [a, c, d]]), union([[a, b, d], [b, c, d]]));
    }

    #[test]
    fn cancelling_triangle_edges_preserves_winding_and_thin_material() {
        let mut triangles = Vec::new();
        for (left, bottom, right, top) in [
            (0.0, 0.0, 8.0, 2.0),
            (0.0, 6.0, 8.0, 8.0),
            (0.0, 2.0, 2.0, 6.0),
            (6.0, 2.0, 8.0, 6.0),
            (3.0, 3.0, 4.0, 4.0),     // Island in the hole.
            (3.5, 3.25, 4.5, 3.75),   // Overlapping coverage.
            (8.0, 8.0, 9.0, 9.0),     // Touches the outer ring at one vertex.
            (10.0, 1.0, 10.002, 4.0), // A disconnected sliver two grid steps wide.
        ] {
            let [a, b, c, d] = [
                Point2::new(left, bottom),
                Point2::new(right, bottom),
                Point2::new(right, top),
                Point2::new(left, top),
            ];
            triangles.extend([[a, b, c], [a, c, d]]);
        }
        triangles.push(triangles[0]);
        triangles.push(triangles[15]);
        let options = OffsetOptions {
            tolerance_mm: 0.008,
        };
        let union = Region2::union_mesh_triangles(&triangles, options).unwrap();
        let ordinary = Region2::union_triangles(&triangles, options).unwrap();
        assert_eq!(union.components().len(), 4);
        assert!((union.area() - 50.256).abs() < 1e-10);
        assert!((union.area() - ordinary.area()).abs() < 1e-10);
        assert!(union.signed_clearance(Point2::new(5.0, 5.0)) < 0.0);
        assert!(union.signed_clearance(Point2::new(3.5, 3.5)) > 0.0);
        assert!(union.signed_clearance(Point2::new(10.001, 2.0)) > 0.0);
    }

    #[test]
    fn union_guard_checks_missing_material_even_when_area_grows() {
        let square = Region2::rectangle(Point2::ZERO, Point2::splat(4.0)).unwrap();
        let source = &square.components()[0].outer;
        let tol = 0.001;
        let wide = Region2::rectangle(Point2::new(-1., -1.), Point2::splat(5.)).unwrap();
        let notch = Region2::rectangle(Point2::new(1., -2.), Point2::new(3., 1.)).unwrap();
        let partial = wide
            .boolean(
                &notch,
                BooleanOp::Difference,
                OffsetOptions { tolerance_mm: tol },
            )
            .unwrap()
            .region;
        assert!(partial.area() > square.area());
        assert_eq!(partial.bounds(), wide.bounds());
        assert!(!union_covers(&partial, source, tol));
        assert!(union_covers(&wide, source, tol));
    }

    #[test]
    fn closing_a_shallow_notch_cannot_erase_the_original_face() {
        // An octagon with the right vertex pulled just inside the chord.
        // Closing rounds the notch but leaves long coincident runs.
        let d = 10.0 * std::f64::consts::FRAC_1_SQRT_2;
        let points = [
            [7.0, 0.0, 0.0],
            [d, d, 0.0],
            [0.0, 10.0, 0.0],
            [-d, d, 0.0],
            [-10.0, 0.0, 0.0],
            [-d, -d, 0.0],
            [0.0, -10.0, 0.0],
            [d, -d, 0.0],
        ];
        let face = Region2::from_contours(
            vec![Contour2::from_bulges(&points, true, 1e-8).unwrap()],
            1e-8,
        )
        .unwrap();
        let options = OffsetOptions {
            tolerance_mm: 0.001,
        };
        let closed = face
            .offset(0.5, options)
            .unwrap()
            .region
            .offset(-0.5, options)
            .unwrap()
            .region;
        for (left, right) in [(&closed, &face), (&face, &closed)] {
            let union = left
                .boolean(right, BooleanOp::Union, options)
                .unwrap()
                .region;
            assert!(union.area() >= face.area() - 0.01, "{}", union.area());
            assert_eq!(union.contains(Point2::ZERO, 0.0), Containment::Inside);
            assert_eq!(
                union.contains(Point2::new(7.05, 0.), 0.0),
                Containment::Outside
            );
        }
    }

    #[test]
    fn projected_triangles_union_across_overlaps_with_mixed_winding() {
        let point = Point2::new;
        let triangles = [
            [point(0.0, 0.0), point(3.0, 0.0), point(0.0, 3.0)],
            [point(1.0, 1.0), point(1.0, 3.0), point(3.0, 1.0)],
            [point(0.0, 0.0), point(0.0, 3.0), point(0.0, 4.0)],
        ];
        let options = OffsetOptions {
            tolerance_mm: 0.001,
        };
        let region = Region2::union_triangles(&triangles, options).unwrap();
        assert_eq!(region.components().len(), 1);
        assert!((region.area() - 6.0).abs() <= options.tolerance_mm);
        assert_eq!(region.contains(point(1.1, 1.1), 0.0), Containment::Inside);
        assert_eq!(region.contains(point(2.5, 2.5), 0.0), Containment::Outside);
        assert!(region.approximation().quantization_grid_mm > 0.0);
    }

    #[test]
    fn projected_triangle_repair_opens_a_valid_hole_at_a_pinched_boundary() {
        let a = Point2::new(0.0, 0.0);
        let b = Point2::new(2.0, 0.0);
        let c = Point2::new(2.0, 1.0);
        let pinch = Point2::new(0.0, 2.0);
        let d = Point2::new(2.0, 3.0);
        let e = Point2::new(0.0, 4.0);
        let f = Point2::new(2.0, 4.0);
        let g = Point2::new(4.0, 0.0);
        let h = Point2::new(4.0, 4.0);
        let triangles = [
            [a, b, c],
            [a, c, pinch],
            [pinch, d, e],
            [d, f, e],
            [b, g, h],
            [b, h, f],
        ];
        let options = OffsetOptions {
            tolerance_mm: 0.001,
        };
        let regions = [
            Region2::union_triangles(&triangles, options).unwrap(),
            Region2::from_projected_triangles(triangles, options.tolerance_mm).unwrap(),
        ];
        for region in regions {
            assert_eq!(region.components().len(), 1);
            assert_eq!(region.components()[0].holes.len(), 1);
            assert!(region.signed_clearance(pinch) > 0.0);
            assert!(region.signed_clearance(Point2::new(1.0, 2.0)) < 0.0);
            assert!(region.area() > 14.0);
            assert!(region.area() <= 14.0 + 40.0 * options.tolerance_mm);
            assert!(region.approximation().normalization_error_mm > 0.0);
        }
    }

    #[test]
    fn projected_triangle_union_retries_the_manifold_shadow_with_a_finer_grid() {
        // A reduced projection of the manifold at the failing roughing level.
        let triangles = [
            [[90.5951, 51.1472], [90.2274, 51.4528], [90.9096, 50.7871]],
            [[46.6065, 30.4593], [45.5089, 29.8106], [46.0688, 30.1188]],
            [[46.6065, 30.4593], [46.0688, 30.1188], [46.2729, 30.2394]],
            [[45.5089, 29.8106], [44.3223, 29.3445], [44.9240, 29.5598]],
            [[46.0688, 30.1188], [45.5089, 29.8106], [45.1447, 29.6465]],
            [[45.0615, 29.6090], [46.1967, 30.1892], [43.3158, 34.3040]],
            [[46.1967, 30.1892], [47.2254, 30.9423], [43.7274, 34.5472]],
            [[43.7274, 34.5472], [43.3158, 34.3040], [46.1967, 30.1892]],
        ]
        .map(|triangle| triangle.map(Point2::from_array));
        let options = OffsetOptions {
            tolerance_mm: 0.00375,
        };
        let region = Region2::union_triangles(&triangles, options).unwrap();

        assert!(region.approximation().quantization_grid_mm <= options.tolerance_mm / 8.0);
        assert!(region.approximation().total_error_mm() <= options.tolerance_mm);
        for triangle in [triangles[0], triangles[5]] {
            let centre = triangle.into_iter().sum::<Point2>() / 3.0;
            assert_eq!(region.contains(centre, 0.0), Containment::Inside);
        }
    }

    #[test]
    fn projected_triangles_preserve_a_resolved_sub_tolerance_island() {
        let triangles = [
            [
                Point2::new(0.0, 0.0),
                Point2::new(3.0, 0.0),
                Point2::new(0.0, 3.0),
            ],
            [
                Point2::new(4.0, 0.0),
                Point2::new(4.00025, 0.0),
                Point2::new(4.00025, 0.00025),
            ],
        ];
        let options = OffsetOptions {
            tolerance_mm: 0.001,
        };
        let region = Region2::union_triangles(&triangles, options).unwrap();
        assert_eq!(region.components().len(), 2);
        assert_eq!(region.approximation().normalization_error_mm, 0.0);
    }
}
