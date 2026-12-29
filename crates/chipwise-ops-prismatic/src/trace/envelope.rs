//! The removal allowed by a projected guide, independent of the generated
//! passes and leads. Enclose a convex cutter with supporting planes. Sweep
//! that polyhedron along each requested chord and up to the entry levels.
//! A single cylinder would also authorize the empty space below a V flank.
use std::f64::consts::{FRAC_PI_2, FRAC_PI_4, TAU};

use chipwise_camcore::{
    pattern::PatternCtx,
    pipeline::{PlanError, PlanErrorKind, Stage},
};
use chipwise_cutter::CutterShape;
use chipwise_geom::{
    Aabb3, Point2, Point3, Unit3,
    removal::{RemovalPlane, RemovalVolume},
};
use chipwise_trig::{acos, cos, sin_cos};

use super::{Trace, trace_error};

// Sag of a circumscribed quarter polygon is r * (sec(pi/(4n)) - 1).
fn divisions(r: f64, sag: f64) -> usize {
    (FRAC_PI_4 / acos(r / (r + sag))).ceil() as usize
}

// Each meridian support is r*cos(angle) - z*sin(angle) <= distance.
// Pad each face by the operation tolerance for sweep certification, and
// limit additional circumscription in either arc to half that tolerance.
fn supports(ctx: &PatternCtx<'_>) -> Result<(usize, Vec<(f64, f64)>), PlanError> {
    let tol = ctx.tolerance.total();
    let radius = ctx.cutter.profile().max_radius();
    let sides = divisions(radius + tol, tol / 2.).max(4);
    if sides > 64 {
        return Err(trace_error(
            ctx,
            None,
            PlanErrorKind::ToleranceNotAchievable,
            "Too many facets for the projected cutter. Check the diameter and tolerance.",
        ));
    }
    let mut bands = vec![(0., radius + tol)];
    match *ctx.cutter.shape() {
        CutterShape::Flat { .. } => (),
        CutterShape::Chamfer {
            tip_diameter,
            half_angle,
            ..
        } => bands.push((half_angle, tip_diameter / 2. * cos(half_angle) + tol)),
        CutterShape::Bull {
            corner_radius: r, ..
        } => {
            let count = divisions(r + tol, tol / 2.);
            for i in 1..count {
                let angle = FRAC_PI_2 * i as f64 / count as f64;
                let (sin, cos) = sin_cos(angle);
                bands.push((angle, (radius - r) * cos - r * sin + r + tol));
            }
        }
        _ => {
            return Err(trace_error(
                ctx,
                None,
                PlanErrorKind::InvalidInput,
                "Project onto faces requires a flat, bull or chamfer mill.",
            ));
        }
    }
    bands.push((FRAC_PI_2, tol));
    Ok((4 * sides, bands))
}

#[derive(Clone, Copy)]
struct Support {
    n: Point3,
    distance: f64,
    advance: f64,
}

impl Support {
    // A translated polyhedron keeps its old facet normals. Its only new
    // facets are extrusions of silhouette edges. At a crossing, blend the
    // two adjacent supports to get a plane parallel to the travel.
    fn bridge(self, other: Self, origin: Point3, planes: &mut Vec<RemovalPlane>) -> Option<()> {
        if self.advance * other.advance < 0. {
            let t = self.advance / (self.advance - other.advance);
            let n = self.n.lerp(other.n, t);
            let d = self.distance + (other.distance - self.distance) * t;
            let normal = Unit3::new(n)?;
            planes.push(RemovalPlane {
                at: origin + normal.get() * (d / n.length()),
                normal,
            });
        }
        Some(())
    }
}

pub(super) fn projected_groove(
    ctx: &PatternCtx<'_>,
    trace: &Trace,
    points: &[Point2],
    rises: &[f64],
) -> Result<Vec<RemovalVolume>, PlanError> {
    let (sides, bands) = supports(ctx)?;
    let tol = ctx.tolerance.total();
    let radius = ctx.cutter.profile().max_radius() + tol;
    let outer = radius / cos(std::f64::consts::PI / sides as f64);
    let lift = |p, z| {
        ctx.chart
            .lift(p, z)
            .map_err(|e| trace_error(ctx, None, PlanErrorKind::InvalidInput, &e.to_string()))
    };
    let invalid = || {
        trace_error(
            ctx,
            None,
            PlanErrorKind::InvalidInput,
            "Invalid projected groove dimensions.",
        )
    };
    let mut cells = Vec::new();
    for (i, pair) in points.windows(2).enumerate() {
        ctx.cancellation.check(ctx.op, Stage::Pattern)?;
        let a = lift(pair[0], trace.final_level + rises[i])?;
        let b = lift(pair[1], trace.final_level + rises[i + 1])?;
        let axis = a.normal.get();
        let travel = b.point - a.point;
        let along = (travel - axis * travel.dot(axis))
            .try_normalize()
            .ok_or_else(invalid)?;
        let across = axis.cross(along);
        let mut planes = Vec::new();
        let mut previous = Vec::<Support>::new();
        for &(angle, distance) in &bands {
            let (down, out) = if angle == FRAC_PI_2 {
                (1., 0.)
            } else {
                sin_cos(angle)
            };
            let mut row = Vec::<Support>::with_capacity(sides);
            for k in 0..sides {
                let (sin, cos) = sin_cos(TAU * k as f64 / sides as f64);
                let n = (along * cos + across * sin) * out - axis * down;
                let support = Support {
                    n,
                    distance,
                    advance: n.dot(travel),
                };
                if k == 0 || out > 0. {
                    let tip = if support.advance > 0. {
                        b.point
                    } else {
                        a.point
                    };
                    planes.push(RemovalPlane {
                        at: tip + n * distance,
                        normal: Unit3::new(n).ok_or_else(invalid)?,
                    });
                }
                if let Some(other) = previous.get(k) {
                    support
                        .bridge(*other, a.point, &mut planes)
                        .ok_or_else(invalid)?;
                }
                if let Some(&other) = row.last() {
                    support
                        .bridge(other, a.point, &mut planes)
                        .ok_or_else(invalid)?;
                }
                row.push(support);
            }
            row[0]
                .bridge(row[sides - 1], a.point, &mut planes)
                .ok_or_else(invalid)?;
            previous = row;
        }
        let (low, high) = if rises[i] <= rises[i + 1] {
            (a.point, b.point)
        } else {
            (b.point, a.point)
        };
        let bottom = low - axis * tol;
        let top = high + axis * (radius + trace.start_level - trace.final_level);
        planes.push(RemovalPlane {
            at: top,
            normal: a.normal,
        });
        let bounds = Aabb3::from_points([
            bottom,
            top,
            low + axis * (top - low).dot(axis),
            high + axis * (bottom - high).dot(axis),
        ])
        .expanded(outer);
        cells.push(RemovalVolume::new(bounds, planes).ok_or_else(invalid)?);
    }
    Ok(cells)
}
