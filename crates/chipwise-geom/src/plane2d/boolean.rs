// SPDX-License-Identifier: MIT
// Copyright (c) 2026 camlib contributors
// Ported from camlib src/planar.rs at d05c0df. See LICENSE.camlib.md.

use super::{Approximation, Contour2, OffsetOptions, Plane2dError, Region2, Result, kernel};
use crate::{Aabb2, Point2};
use cavalier_contours::polyline::{self, *};
use clipper2_rust::{
    ClipType, Clipper64, ClipperOffset, EndType, FillRule, JoinType, Path64, Point64,
};
use serde::{Deserialize, Serialize};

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
    /// or crossing rings after quantization. This construction is useful for
    /// facet soups containing projected overlaps and tiny seams.
    pub fn union_triangles(triangles: &[[Point2; 3]], options: OffsetOptions) -> Result<Self> {
        let tolerance = options.checked_tolerance()?;
        let grid = (tolerance / 8.0).max(1e-8);
        let mut bounds = Aabb2::empty();
        for &point in triangles.iter().flatten() {
            if !point.is_finite() {
                return Err(Plane2dError::Resolution("non-finite projected triangle"));
            }
            bounds.include_point(point);
        }
        let origin = kernel::origin(bounds);
        let mut paths = Vec::new();
        for triangle in triangles {
            let mut points = [Point64::new(0, 0); 3];
            for (&point, target) in triangle.iter().zip(&mut points) {
                let p = (point - origin) / grid;
                if !p.is_finite() || p.abs().max_element() > 1e14 {
                    return Err(Plane2dError::Resolution(
                        "projected triangle coordinate outside construction range",
                    ));
                }
                *target = Point64::new(p.x.round() as i64, p.y.round() as i64);
            }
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
            return Ok(Self::default());
        }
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
                let increment = 4.0;
                let mut offset = ClipperOffset::new(2.0, 0.25, false, false);
                offset.add_paths(&union, JoinType::Round, EndType::Polygon);
                let mut healed = Vec::new();
                offset.execute(increment, &mut healed);
                if healed.is_empty() {
                    return Err(Plane2dError::Kernel(
                        "projected triangle repair lost the union",
                    ));
                }
                projected_region(
                    &healed,
                    origin,
                    grid,
                    Approximation {
                        normalization_error_mm: increment * grid,
                        quantization_grid_mm: 2.0 * grid,
                        ..Approximation::default()
                    },
                )
            }
            Err(error) => Err(error),
        }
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
    let grid = (tol / 128.0).max(1e-8);
    let mut clipper = Clipper64::new();
    clipper.add_subject(&kernel::integer_paths(a, origin, grid, chord)?);
    clipper.add_clip(&kernel::integer_paths(b, origin, grid, chord)?);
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

pub(super) fn union_projected_triangles(triangles: &[[Point2; 3]], tol: f64) -> Result<Region2> {
    let bounds = Aabb2::from_points(triangles.iter().flatten());
    let origin = kernel::origin(bounds);
    let grid = (tol / 128.0).max(1.0e-9);
    let mut subject = Vec::with_capacity(triangles.len());
    for &[a, b, c] in triangles {
        let coordinate = |p| kernel::integer_coordinate(p, origin, grid);
        let (a, mut b, mut c) = (coordinate(a)?, coordinate(b)?, coordinate(c)?);
        let cross = i128::from(b.x - a.x) * i128::from(c.y - a.y)
            - i128::from(b.y - a.y) * i128::from(c.x - a.x);
        if cross < 0 {
            std::mem::swap(&mut b, &mut c);
        }
        if cross != 0 {
            subject.push(vec![a, b, c]);
        }
    }
    let mut clipper = Clipper64::new();
    clipper.add_subject(&subject);
    clipper.set_preserve_collinear(false);
    let mut closed = Vec::new();
    if !clipper.execute(ClipType::Union, FillRule::NonZero, &mut closed, None) {
        return Err(Plane2dError::Kernel("integer triangle union failed"));
    }
    let approximation = Approximation {
        quantization_grid_mm: grid,
        ..Approximation::default()
    };
    if let Ok(region) = kernel::integer_result(closed.clone(), origin, grid, tol, approximation) {
        return Ok(region);
    }
    // A union from close tessellation seams can still contain a slit or a
    // hole touching the outer loop. Close tolerance-sized contacts before
    // asking the region type for simple closed boundaries.
    let dilation = tol * 0.5;
    let chord = tol / 16.0;
    let mut offset = ClipperOffset::new(2.0, chord / grid, false, false);
    offset.add_paths(&closed, JoinType::Round, EndType::Polygon);
    let mut repaired = Vec::new();
    offset.execute(dilation / grid, &mut repaired);
    if offset.error_code() != 0 {
        return Err(Plane2dError::Kernel(
            "triangle union could not close tessellation seams",
        ));
    }
    kernel::integer_result(
        repaired,
        origin,
        grid,
        tol,
        Approximation {
            chord_error_mm: chord,
            quantization_grid_mm: 2.0 * grid,
            normalization_error_mm: dilation,
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Containment;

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
        let region = Region2::union_triangles(&triangles, options).unwrap();
        assert_eq!(region.components().len(), 1);
        assert_eq!(region.components()[0].holes.len(), 1);
        assert!(region.signed_clearance(pinch) > 0.0);
        assert!(region.signed_clearance(Point2::new(1.0, 2.0)) < 0.0);
        assert!(region.area() > 14.0);
        assert!(region.area() <= 14.0 + 40.0 * options.tolerance_mm);
        assert!(region.approximation().normalization_error_mm > 0.0);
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
