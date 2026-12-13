//! Planar contact paths lifted to a single STEP face for a ball cutter.
use super::{XY, dist};
use crate::freeform::FreeformFace;
use crate::strategy::{
    Pass, Pattern, PatternCtx, PlanError,
    pattern::PassInfo,
    pipeline::{PlanErrorKind, Projection, Stage},
};
use chipwise_cutter::CutterShape;
use chipwise_geom::{Point3, Polyline3, Unit3, Vec3};

/// Convert ordered contact polylines into ball-tip guides for vertical
/// projection in part coordinates. Use either the original traversal or
/// the output of [connect](super::connect). Does not add links or rim cuts.
///
/// Both contact XY and the projection direction (+Z toward the start
/// of each locate line) are in the part frame, independent of the operation
/// chart and spindle. This pattern overrides the operation projection.
/// Supply a regular, upward-facing height patch. Use the current selected
/// face and a matching operation axis policy. For simultaneous motion use
/// this same instance as the operation's [AxisPolicy](crate::strategy::AxisPolicy).
/// Fixed and indexed operations keep their own policy and must supply its
/// constant direction here. The field takes tip XY in the part frame.
/// Guide construction solves for a tip whose oriented ball center matches
/// the normal offset. A smooth field with radius times Lipschitz constant
/// below one is contractive. Unresolved samples fail the entire pattern.
///
/// The step controls sampling density, not a chord error or scallop bound.
/// Projection and the shared chain still own the final height, tool pose,
/// stock, and collision checks. Check achieved coverage on the posted path.
pub struct BallGuides<'a> {
    /// Selected STEP face in part coordinates.
    pub face: &'a FreeformFace<'a>,
    /// Clipped contact XY polylines in mm with distinct adjacent vertices.
    pub paths: &'a [Vec<XY>],
    /// Lower and upper part Z in mm for the projection rays.
    pub z_range: [f64; 2],
    /// Maximum XY distance between consecutive contact samples in mm.
    pub step: f64,
    /// Limit on the total number of projected samples, endpoints included.
    pub max_samples: usize,
    /// Deterministic spindle direction at part-frame tip XY in mm.
    pub tip_axis: &'a (dyn Fn(XY) -> Unit3 + Send + Sync),
}

fn count(a: XY, b: XY, step: f64, remaining: usize) -> Option<usize> {
    let n = (dist(a, b) / step).ceil();
    (n >= 1. && n <= remaining as f64 && n < usize::MAX as f64).then_some(n as usize)
}

fn offset(p: Point3, n: Vec3, r: f64, axis: &dyn Fn(XY) -> Unit3) -> Option<Point3> {
    if !n.is_normalized() || n.z <= 0. {
        return None;
    }
    let center = p + n * r;
    let mut tip = center - axis([center.x, center.y]).get() * r;
    // Check the actual center residual at the returned point. For a
    // constant or offset-invariant field the first guess already works.
    for _ in 0..24 {
        let d = axis([tip.x, tip.y]).get();
        if (tip + d * r - center).length() <= 1e-9 {
            return (n.dot(d) > 0.).then_some(tip);
        }
        tip = center - d * r;
    }
    None
}

impl crate::strategy::AxisPolicy for BallGuides<'_> {
    fn axis(
        &self,
        at: &crate::strategy::axis::PassPoint,
        _: &crate::strategy::axis::AxisCtx<'_>,
    ) -> crate::strategy::axis::AxisRequest {
        use crate::strategy::axis::{AxisFreedom, AxisRequest};
        AxisRequest::new(
            (self.tip_axis)([at.guide.x, at.guide.y]),
            AxisFreedom::Exact,
        )
    }
}

#[cfg(test)]
mod spacing_tests;

// Partition an entire contact edge before the shared resolver seeds each
// projected segment. Check the actual chords, even for nonlinear offsets.
// A failed trial grows geometrically after one near-threshold retry.
fn spaced_edge(
    a: XY,
    b: XY,
    step: f64,
    tip_step: f64,
    remaining: usize,
    project: impl Fn(XY) -> Result<Point3, PlanError>,
) -> Result<Option<Vec<Point3>>, PlanError> {
    if !(step.is_finite() && step > 0. && tip_step.is_finite() && tip_step > 0.) {
        return Ok(None);
    }
    let Some(min) = count(a, b, step, remaining) else {
        return Ok(None);
    };
    let start = project(a)?;
    let end = project(b)?;
    let ratio = start.distance(end) / tip_step;
    if !ratio.is_finite() {
        return Ok(None);
    }
    let mut n = min.max(ratio.ceil() as usize);
    let mut retry = false;
    while n <= remaining {
        let mut points = vec![start];
        let mut longest = 0_f64;
        for j in 1..=n {
            let t = j as f64 / n as f64;
            let q = if j == n {
                end
            } else {
                project(std::array::from_fn(|k| a[k] * (1. - t) + b[k] * t))?
            };
            let d = points[j - 1].distance(q);
            if !d.is_finite() {
                return Ok(None);
            }
            longest = longest.max(d);
            if j < n {
                points.push(q);
            }
        }
        if longest <= tip_step {
            return Ok(Some(points));
        }
        if n == remaining {
            break;
        }
        let growth = if retry { n.div_ceil(8) } else { 1 };
        n = n.saturating_add(growth).min(remaining);
        retry = true;
    }
    Ok(None)
}

pub(super) struct Spaced<'a>(pub(super) &'a BallGuides<'a>, pub(super) f64);
impl Pattern for Spaced<'_> {
    fn requires_containment_overlap(&self) -> bool {
        true
    }
    fn generate(&self, ctx: &PatternCtx<'_>) -> Result<Vec<Pass>, PlanError> {
        self.0.generate_inner(ctx, Some(self.1))
    }
}

impl Pattern for BallGuides<'_> {
    fn requires_containment_overlap(&self) -> bool {
        true
    }

    fn generate(&self, ctx: &PatternCtx<'_>) -> Result<Vec<Pass>, PlanError> {
        self.generate_inner(ctx, None)
    }
}

impl BallGuides<'_> {
    fn generate_inner(
        &self,
        ctx: &PatternCtx<'_>,
        tip_step: Option<f64>,
    ) -> Result<Vec<Pass>, PlanError> {
        let fail = |location, message: &str| {
            PlanError::new(
                ctx.op,
                Stage::Pattern,
                location,
                PlanErrorKind::InvalidInput,
                message,
            )
        };
        let CutterShape::Ball { diameter } = ctx.cutter.shape() else {
            return Err(fail(None, "Ball contact guides require a ball cutter"));
        };
        let radius = *diameter / 2.;
        let [lo, hi] = self.z_range;
        if !(hi > lo
            && (hi - lo).is_finite()
            && self.step > 0.
            && self.step.is_finite()
            && radius > 0.
            && radius.is_finite())
            || self.paths.is_empty()
        {
            return Err(fail(
                None,
                "Invalid contact paths, sampling step, radius or projection interval",
            ));
        }
        let mut remaining = self.max_samples;
        let budget = || fail(None, "Invalid contact segment or sample limit exceeded");
        let project = |[x, y]: XY| {
            ctx.cancellation.check(ctx.op, Stage::Pattern)?;
            let origin = Point3::new(x, y, hi);
            let hit = self
                .face
                .project(origin.to_array(), [0., 0., -1.], hi - lo)
                .map_err(|err| fail(Some(origin), &err.to_string()))?;
            let contact = Point3::new(x, y, hit.point[2]);
            let tip = offset(contact, Vec3::from_array(hit.normal), radius, self.tip_axis)
                .ok_or_else(|| {
                    fail(
                        Some(contact),
                        "Cannot resolve tip direction and cutting hemisphere on an upward face",
                    )
                })?;
            Ok::<_, PlanError>(Point3::new(tip.x, tip.y, lo))
        };
        let mut passes = Vec::new();
        for (i, path) in self.paths.iter().enumerate() {
            let id = u32::try_from(i).map_err(|_| budget())?;
            if path.len() < 2 {
                return Err(fail(None, "Contact path needs at least two points"));
            }
            remaining = remaining.checked_sub(1).ok_or_else(budget)?;
            let mut points = vec![];
            for pair in path.windows(2) {
                let (a, b) = (pair[0], pair[1]);
                if a == b {
                    return Err(fail(None, "Coincident adjacent contact points"));
                }
                if let Some(limit) = tip_step {
                    let edge = spaced_edge(a, b, self.step, limit, remaining, &project)?
                        .ok_or_else(budget)?;
                    remaining -= edge.len();
                    points.extend(edge);
                    continue;
                }
                let n = count(a, b, self.step, remaining).ok_or_else(budget)?;
                remaining -= n;
                for j in 0..n {
                    let t = j as f64 / n as f64;
                    points.push(project(std::array::from_fn(|k| {
                        a[k] * (1. - t) + b[k] * t
                    }))?);
                }
            }
            points.push(project(path[path.len() - 1])?);
            passes.push(Pass::Guide {
                info: PassInfo::cut(id, ctx.depth),
                path: Polyline3::new(points).map_err(|_| fail(None, "Invalid ball-tip guide"))?,
                projection: Some(Projection::Fixed(Unit3::Z)),
            });
        }
        Ok(passes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn projection_uses_the_selected_cutter_and_refuses_incomplete_guides() {
        use crate::{
            Part,
            freeform::FaceId,
            strategy::{chart::PlaneChart, pipeline::CancellationToken},
        };
        use chipwise_cutter::Cutter;
        use chipwise_geom::{Rigid, glam::DQuat, tolerance::ToleranceBudget};
        use chipwise_toolpath::OpId;
        let part = Part::from_step(include_bytes!(
            "../../../../../cam/fixtures/coupons/bank.step"
        ))
        .unwrap();
        let face = part.freeform_face(FaceId(0)).unwrap();
        let paths = [vec![[0., 0.], [1., 0.]], vec![[1., 1.], [0., 1.]]];
        let chart =
            PlaneChart::new(Rigid::from_rotation_translation(DQuat::IDENTITY, Vec3::ZERO).unwrap());
        let mut pattern = BallGuides {
            face: &face,
            paths: &paths,
            z_range: [-2., 2.],
            step: 0.5,
            max_samples: 6,
            tip_axis: &|_| Unit3::Z,
        };
        let flat = Cutter::new(CutterShape::Flat { diameter: 6. }, 12.).unwrap();
        let mut ctx = PatternCtx {
            op: &OpId("bank".into()),
            chart: &chart,
            region: None,
            cutter: &flat,
            tolerance: &ToleranceBudget::finishing(),
            stock: None,
            depth: 0.25,
            cancellation: &CancellationToken::default(),
        };
        assert_eq!(
            pattern.generate(&ctx).unwrap_err().kind,
            PlanErrorKind::InvalidInput
        );
        // z = 0.09 (x-y). The two rows traverse in opposite directions.
        let normal = Unit3::new(Vec3::new(-0.09, 0.09, 1.)).unwrap().get();
        for diameter in [3., 6.] {
            let cutter = Cutter::new(CutterShape::Ball { diameter }, 12.).unwrap();
            let ball_ctx = PatternCtx {
                cutter: &cutter,
                ..ctx
            };
            let passes = pattern.generate(&ball_ctx).unwrap();
            assert_eq!(passes.len(), 2);
            for (i, pass) in passes.iter().enumerate() {
                let Pass::Guide { info, path, .. } = pass else {
                    panic!("expected a guide")
                };
                assert_eq!(*info, PassInfo::cut(i as u32, ctx.depth));
                assert_eq!(path.points().len(), 3);
                let first = path.points()[0];
                assert!((first.x - paths[i][0][0] - normal.x * diameter / 2.).abs() < 1e-9);
                assert!((first.y - paths[i][0][1] - normal.y * diameter / 2.).abs() < 1e-9);
                assert_eq!(first.z, -2.);
            }
        }
        let ball = Cutter::new(CutterShape::Ball { diameter: 6. }, 12.).unwrap();
        ctx.cutter = &ball;
        // The inclined bank translates these horizontal guides by the
        // normal offset. The chord cap applies before resolving tip Z.
        assert!(Spaced(&pattern, 0.26).generate(&ctx).is_err());
        let finer = BallGuides {
            max_samples: 10,
            ..pattern
        };
        for guide in Spaced(&finer, 0.26).generate(&ctx).unwrap() {
            let Pass::Guide { path, .. } = guide else {
                panic!("expected a guide")
            };
            assert_eq!(path.points().len(), 5);
            for pair in path.points().windows(2) {
                assert_eq!([pair[0].z, pair[1].z], [-2.; 2]);
                assert!((pair[0].distance(pair[1]) - 0.25).abs() < 1e-9);
            }
        }
        // A tilted spindle changes the guide XY. A translated, rotated
        // operation chart changes neither part coordinates nor the locate ray.
        let tilted_chart = PlaneChart::new(
            Rigid::from_rotation_translation(DQuat::from_rotation_y(0.5), Vec3::new(1., 2., 3.))
                .unwrap(),
        );
        let axis = Unit3::new(Vec3::new(0., 3., 4.)).unwrap();
        let tilt = |_: XY| axis;
        let tilted = BallGuides {
            tip_axis: &tilt,
            ..pattern
        };
        let passes = tilted
            .generate(&PatternCtx {
                chart: &tilted_chart,
                ..ctx
            })
            .unwrap();
        let Pass::Guide {
            path, projection, ..
        } = &passes[0]
        else {
            panic!("expected a guide")
        };
        assert_eq!(*projection, Some(Projection::Fixed(Unit3::Z)));
        let first = path.points()[0];
        assert!((first.x - normal.x * 3.).abs() < 1e-9);
        assert!((first.y - (normal.y - 0.6) * 3.).abs() < 1e-9);
        assert_eq!(first.z, -2.);
        let repeated = [vec![[0., 0.], [0., 0.]]];
        let invalid = BallGuides {
            paths: &repeated,
            ..pattern
        };
        assert!(
            invalid
                .generate(&ctx)
                .unwrap_err()
                .message
                .contains("Coincident")
        );
        pattern.max_samples = 5;
        assert!(pattern.generate(&ctx).is_err());
        pattern.max_samples = 6;
        pattern.z_range = [1., 2.];
        let miss = pattern.generate(&ctx).unwrap_err();
        assert_eq!(miss.stage, Stage::Pattern);
        assert_eq!(miss.location, Some(Point3::new(0., 0., 2.)));
        pattern.z_range = [-2., 2.];
        ctx.cancellation.cancel();
        assert_eq!(
            pattern.generate(&ctx).unwrap_err().kind,
            PlanErrorKind::Cancelled
        );
    }

    #[test]
    fn tip_field_must_reconstruct_the_requested_center() {
        let p = Point3::new(1., -1., 0.);
        let field = |[x, y]: XY| Unit3::new(Vec3::new(0.12 + 0.03 * x, 0.02 * y, 1.)).unwrap();
        for r in [1.5, 3.] {
            let center = p + Vec3::Z * r;
            let error = |tip: Point3| (tip + field([tip.x, tip.y]).get() * r - center).length();
            assert!(error(center - field([p.x, p.y]).get() * r) > 0.005);
            assert!(error(offset(p, Vec3::Z, r, &field).unwrap()) <= 1e-9);
        }
        // Crossing the discontinuity flips the direction at every iterate.
        let flip =
            |[x, _]: XY| Unit3::new(Vec3::new(if x >= p.x { 1. } else { -1. }, 0., 2.)).unwrap();
        assert!(offset(p, Vec3::Z, 3., &flip).is_none());
    }

    #[test]
    fn orientation_moves_tip_but_preserves_center() {
        let p = Point3::new(2., 3., 0.4);
        let n = Unit3::new(Vec3::new(1., -2., 5.)).unwrap().get();
        for r in [1.5, 3.] {
            for d in [Unit3::Z, Unit3::new(Vec3::new(-1., 1., 5.)).unwrap()] {
                let tip = offset(p, n, r, &|_| d).unwrap();
                for (a, b) in (tip + d.get() * r)
                    .to_array()
                    .into_iter()
                    .zip((p + n * r).to_array())
                {
                    assert!((a - b).abs() < 1e-12);
                }
            }
        }
        assert!(offset(p, n, 3., &|_| Unit3::new(-n).unwrap()).is_none());
        assert!(offset(p, -n, 3., &|_| Unit3::Z).is_none());
    }
    #[test]
    fn sample_limits_do_not_coarsen_the_path() {
        let a = [0., 0.];
        let b = [1., 0.];
        assert_eq!(count(a, b, 0.25, 4), Some(4));
        assert_eq!(count(a, b, 0.25, 3), None);
        assert_eq!(count(a, a, 0.25, 4), None);
        assert_eq!(count(a, b, 1e-300, usize::MAX), None);
        assert_eq!(count(a, [f64::NAN, 1.], 1., 1), None);
    }
}
