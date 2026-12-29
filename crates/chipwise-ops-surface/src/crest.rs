//! Spacing a family of parallel planes through the fixed-axis ball centers.
//!
//! Parallel and Waterline differ only in the direction of the plane normal.
//! This is a local spacing estimate on the drive mesh. The ordinary contact,
//! trim and link stages still decide which portions can actually be cut.

use std::collections::{BTreeMap, BTreeSet};

use chipwise_camcore::{
    axis::ExplicitAxes,
    chart::StandardChart,
    pattern::PatternCtx,
    pipeline::{OpInput, PlanError, PlanErrorKind, Projection, Stage},
    select::{Selection, Target},
};
use chipwise_cutter::CutterShape;
use chipwise_geom::{
    Point2, Point3, PointIn, SurfaceHint, TriMesh, Unit3, UnitIn, Vec2, Vec3, VecIn,
};

use crate::scallop::analytic_normal;

pub(crate) struct Crest<'a> {
    pub mesh: &'a TriMesh,
    pub allowance_mm: f64,
    pub target_mm: f64,
}

pub(crate) enum Family {
    Rows { origin: Point2, across: Vec2 },
    Levels { flat_triangles: BTreeSet<u32> },
}

fn invalid(ctx: &PatternCtx<'_>, message: &str) -> PlanError {
    PlanError::new(
        ctx.op,
        Stage::Pattern,
        None,
        PlanErrorKind::InvalidInput,
        message,
    )
}

fn unresolved(ctx: &PatternCtx<'_>, message: impl Into<String>) -> PlanError {
    PlanError::new(
        ctx.op,
        Stage::Pattern,
        None,
        PlanErrorKind::ToleranceNotAchievable,
        message,
    )
}

// The default On implementation traces a boundary instead of generating rows.
pub(crate) fn boundary_only(ctx: &PatternCtx<'_>) -> PlanError {
    invalid(
        ctx,
        "On follows a single boundary. Choose Center, Inside or Outside for spaced passes, or clear Scallop height.",
    )
}

pub(crate) fn check_job(
    ctx: &PatternCtx<'_>,
    job: &OpInput<'_>,
    allowance_mm: f64,
) -> Result<(), PlanError> {
    let Some(StandardChart::Plane(frame)) = ctx.chart.standard() else {
        return Err(invalid(
            ctx,
            "Choose a plane chart for geometric scallop control.",
        ));
    };
    let normal = frame.apply_unit(UnitIn::new(Unit3::Z)).into_inner();
    let fixed = matches!(
        job.policy.explicit_axes(),
        ExplicitAxes::Fixed(axis) if axis.angle_to(&normal) <= 1e-10
    );
    let projected = match &job.projection {
        Projection::ToolAxis | Projection::ChartNormal => true,
        Projection::Fixed(axis) => axis.angle_to(&normal) <= 1e-10,
        _ => false,
    };
    if !fixed || !job.policy.is_constant() || !projected {
        return Err(invalid(
            ctx,
            "Geometric scallop control needs a fixed tool axis and projection normal to the chart.",
        ));
    }
    if job.allowance != allowance_mm {
        return Err(invalid(
            ctx,
            "Use the same stock to leave for scallop spacing and cutter contact.",
        ));
    }
    Ok(())
}

impl Crest<'_> {
    fn ball(&self, ctx: &PatternCtx<'_>) -> Result<(f64, f64), PlanError> {
        let CutterShape::Ball { diameter } = *ctx.cutter.shape() else {
            return Err(invalid(
                ctx,
                "Select a ball mill for geometric scallop control.",
            ));
        };
        let r = diameter * 0.5;
        if !(self.allowance_mm.is_finite()
            && self.allowance_mm >= 0.0
            && self.target_mm > 0.0
            && self.target_mm < r)
        {
            return Err(invalid(
                ctx,
                "Use nonnegative stock to leave and a positive scallop height smaller than the ball radius.",
            ));
        }
        // Leave the planning budget intact for contact, fitting and downstream
        // deviations. This margin does not establish the accuracy of the CAD mesh.
        let tolerance = ctx.tolerance.total();
        let h = self.target_mm - tolerance;
        if h <= 0.0 {
            return Err(unresolved(
                ctx,
                format!(
                    "Scallop height {} mm must exceed the {} mm planning tolerance. Tighten the finish tolerance or increase the scallop height.",
                    self.target_mm, tolerance
                ),
            ));
        }
        Ok((r, 2.0 * (h * (2.0 * r - h)).sqrt()))
    }

    pub fn flat_pitch(&self, ctx: &PatternCtx<'_>) -> Result<f64, PlanError> {
        self.ball(ctx).map(|(_, pitch)| pitch)
    }

    pub fn schedule(
        &self,
        ctx: &PatternCtx<'_>,
        selection: Option<&Selection>,
        family: Family,
        bounds: [f64; 2],
        cap: f64,
    ) -> Result<Vec<f64>, PlanError> {
        let (radius, pitch) = self.ball(ctx)?;
        let Some(StandardChart::Plane(frame)) = ctx.chart.standard() else {
            return Err(invalid(
                ctx,
                "Geometric scallop control needs a plane chart and a fixed normal tool axis.",
            ));
        };
        let (origin, direction) = match family {
            Family::Rows { origin, across } => (origin.extend(0.0), across.extend(0.0)),
            Family::Levels { .. } => (Point3::ZERO, Vec3::Z),
        };
        let direction = frame.apply_vec(VecIn::new(direction)).into_inner();
        let normal_axis = frame.apply_unit(UnitIn::new(Unit3::Z)).into_inner();
        let axis = normal_axis.get();
        let origin = frame.apply_point(PointIn::new(origin)).into_inner() + radius * axis;
        let mesh = self.mesh;
        let mut strips = Vec::new();
        let faces = match selection.map(|s| &s.target) {
            Some(Target::Faces(ids)) => Some(ids.iter().copied().collect::<BTreeSet<_>>()),
            _ => None,
        };
        for face in mesh.faces() {
            if faces.as_ref().is_some_and(|ids| !ids.contains(&face.id)) {
                continue;
            }
            let triangles = || {
                mesh.face_triangle_ranges(face.id)
                    .iter()
                    .flat_map(|range| range.clone())
            };
            // Accumulate normals only within this face. Averaging the top
            // and bore normals at a trim would create a fictitious fillet.
            let mut normals = BTreeMap::new();
            if face.hint == SurfaceHint::Freeform {
                for i in triangles() {
                    if i % 1024 == 0 {
                        ctx.cancellation.check(ctx.op, Stage::Pattern)?;
                    }
                    let Some(n) = mesh.triangle_normal(i) else {
                        continue;
                    };
                    let vertices = mesh.triangles()[i as usize];
                    let p = vertices.map(|v| mesh.vertices()[v as usize]);
                    for j in 0..3 {
                        let a = Unit3::new(p[(j + 1) % 3] - p[j]);
                        let b = Unit3::new(p[(j + 2) % 3] - p[j]);
                        if let (Some(a), Some(b)) = (a, b) {
                            *normals.entry(vertices[j]).or_insert(Vec3::ZERO) +=
                                a.angle_to(&b) * n.get();
                        }
                    }
                }
            }
            for i in triangles() {
                if i % 1024 == 0 {
                    ctx.cancellation.check(ctx.op, Stage::Pattern)?;
                }
                let Some(normal) = mesh.triangle_normal(i) else {
                    continue;
                };
                let n = normal.get();
                let dot = n.dot(axis);
                if dot < -1e-12 || (matches!(family, Family::Rows { .. }) && dot <= 1e-12) {
                    continue;
                }
                if let Some((lo, hi)) = selection.and_then(|s| s.slope) {
                    let slope = normal.angle_to(&normal_axis);
                    if slope < lo - 1e-12 || slope > hi + 1e-12 {
                        continue;
                    }
                }
                let vertices = mesh.triangles()[i as usize];
                let points = vertices.map(|v| mesh.vertices()[v as usize]);
                if let Some((lo, hi)) = selection.and_then(|s| s.height) {
                    let heights =
                        points.map(|p| frame.inverse().apply_point(PointIn::new(p)).into_inner().z);
                    if heights.iter().all(|&z| z < lo) || heights.iter().all(|&z| z > hi) {
                        continue;
                    }
                }
                if let Family::Levels { flat_triangles } = &family {
                    // Flat cleanup already covers these at the detected height.
                    // A vanishing axial projection must not multiply near-equal
                    // levels on a numerically horizontal face.
                    if flat_triangles.contains(&i) {
                        continue;
                    }
                    // The locator actually cuts the facets. Around a stationary
                    // height, vertex normals can span both sides of a turn and
                    // their offsets can skip a shallow facet's entire tip band.
                    // Keep its plane demand alongside the curved estimate.
                    let heights =
                        points.map(|p| (p - origin).dot(axis) + (radius + self.allowance_mm) * dot);
                    let low = heights
                        .into_iter()
                        .fold(f64::INFINITY, f64::min)
                        .max(bounds[0]);
                    let high = heights
                        .into_iter()
                        .fold(f64::NEG_INFINITY, f64::max)
                        .min(bounds[1]);
                    let slope = n.cross(axis).length();
                    if high > low && slope > 1e-12 {
                        strips.push(Strip {
                            low,
                            high,
                            pitch: pitch * slope,
                        });
                    }
                }
                let normals = vertices.map(|v| {
                    let reference = normals
                        .get(&v)
                        .copied()
                        .and_then(Unit3::new)
                        .unwrap_or(normal);
                    analytic_normal(face.hint, mesh.vertices()[v as usize], reference).get()
                });
                let p = [0, 1, 2].map(|j| points[j] - origin + self.allowance_mm * normals[j]);
                let c = [0, 1, 2].map(|j| p[j] + radius * normals[j]);
                let positions = c.map(|v| v.dot(direction));
                let low = positions
                    .into_iter()
                    .fold(f64::INFINITY, f64::min)
                    .max(bounds[0]);
                let high = positions
                    .into_iter()
                    .fold(f64::NEG_INFINITY, f64::max)
                    .min(bounds[1]);
                if high <= low {
                    continue;
                }
                // At a nonregular offset there is no smooth local metric.
                // Use the facet's own plane for the estimate. Whether either
                // neighboring pass survives contact remains a separate question.
                let stretch =
                    transverse(p, c, direction).unwrap_or_else(|| n.cross(direction).length());
                if stretch > 1e-12 {
                    strips.push(Strip {
                        low,
                        high,
                        pitch: pitch * stretch,
                    });
                }
            }
        }
        distribute(ctx, strips, bounds, cap.min(pitch))
    }
}

// Over a small contact displacement dP on the allowance surface and the
// corresponding ball-center displacement dC, the midpoint crest is about
// dP·dC/(8R). In the two triangle edge coordinates write this product as
// x'Gx and the change in guide coordinate as u'x. Minimizing x'Gx along
// the feed for unit change of coordinate gives 1/(u' inv(G) u). Use the
// exact planar chord for the nominal pitch, then apply this stretch.
fn transverse(p: [Vec3; 3], c: [Vec3; 3], direction: Vec3) -> Option<f64> {
    let [a, b] = [p[1] - p[0], p[2] - p[0]];
    let [v, w] = [c[1] - c[0], c[2] - c[0]];
    let (xx, xy, yy) = (a.dot(v), 0.5 * (a.dot(w) + b.dot(v)), b.dot(w));
    let det = xx * yy - xy * xy;
    if !(xx > 0.0 && yy > 0.0 && det > 1e-12 * xx * yy) {
        return None;
    }
    let (x, y) = (v.dot(direction), w.dot(direction));
    let squared = (yy * x * x - 2.0 * xy * x * y + xx * y * y) / det;
    (squared >= 0.0 && squared.is_finite()).then(|| squared.sqrt())
}

struct Strip {
    low: f64,
    high: f64,
    pitch: f64,
}

// Integrate the strictest local row density across overlapping triangles.
// Half a unit of integrated demand at either edge, and at most one unit
// between neighbors. A constant cap is present even in gaps and at trims.
fn distribute(
    ctx: &PatternCtx<'_>,
    mut strips: Vec<Strip>,
    [low, high]: [f64; 2],
    cap: f64,
) -> Result<Vec<f64>, PlanError> {
    if high <= low {
        return Ok(Vec::new());
    }
    strips.push(Strip {
        low,
        high,
        pitch: cap,
    });
    let mut events = Vec::with_capacity(2 * strips.len());
    for (i, strip) in strips.iter().enumerate() {
        events.push((strip.low, i, true));
        events.push((strip.high, i, false));
    }
    events.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
    let mut active = BTreeSet::new();
    let mut start = low;
    let mut integral = 0.0;
    let mut segments = Vec::new();
    for (j, (end, i, enter)) in events.into_iter().enumerate() {
        if j % 4096 == 0 {
            ctx.cancellation.check(ctx.op, Stage::Pattern)?;
        }
        if end > start {
            // Positive floating-point bit patterns sort by increasing value.
            let &(bits, _) = active.first().expect("the cap spans the domain");
            let pitch = f64::from_bits(bits);
            integral += (end - start) / pitch;
            segments.push((integral, end, pitch));
            start = end;
        }
        let key = (strips[i].pitch.to_bits(), i);
        if enter {
            active.insert(key);
        } else {
            active.remove(&key);
        }
    }
    let count = integral.ceil();
    if !(1.0..=100_000.0).contains(&count) {
        return Err(unresolved(
            ctx,
            "Scallop control exceeds the supported row or level count. Increase the scallop height, narrow the selection or tighten the finish tolerance.",
        ));
    }
    let mut offsets = Vec::with_capacity(count as usize);
    let mut segment = 0;
    for i in 0..count as usize {
        let station = (i as f64 + 0.5) * (integral / count);
        while segments[segment].0 < station {
            segment += 1;
        }
        let (sum, end, pitch) = segments[segment];
        offsets.push(end - (sum - station) * pitch);
    }
    let epsilon = 128.0 * f64::EPSILON * (1.0 + low.abs().max(high.abs()));
    if offsets.windows(2).any(|pair| pair[1] - pair[0] <= epsilon) {
        return Err(unresolved(
            ctx,
            "Scallop spacing cannot resolve distinct passes. Increase the height or narrow the selected slope range.",
        ));
    }
    Ok(offsets)
}

#[cfg(test)]
mod tests;
