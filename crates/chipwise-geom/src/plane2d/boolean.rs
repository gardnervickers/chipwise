// SPDX-License-Identifier: MIT
// Copyright (c) 2026 camlib contributors
// Ported from camlib src/planar.rs at d05c0df. See LICENSE.camlib.md.

use super::{Approximation, OffsetOptions, Plane2dError, Region2, Result, kernel};
use crate::{Aabb2, Point2};
use cavalier_contours::polyline::{self, *};
use clipper2_rust::{ClipType, Clipper64, ClipperOffset, EndType, FillRule, JoinType};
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
