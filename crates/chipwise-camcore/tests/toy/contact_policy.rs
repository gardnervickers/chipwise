use super::*;
use chipwise_camcore::{
    pattern::{Pass, PassInfo, Pattern, PatternCtx},
    pipeline::{Projection, ResolvedOperation, SplitReason},
};
use chipwise_geom::Polyline3;

#[path = "../../../chipwise-geom/tests/mesh_queries/coupons.rs"]
mod coupons;

const FEATURE_LEAD: f64 = 60.0_f64.to_radians();
const COARSE_SPHERE_RADIUS: f64 = 3.0;

struct Guides {
    center_x: f64,
    half_width: f64,
    depth: f64,
    rows: Vec<f64>,
}

impl Pattern for Guides {
    fn generate(&self, _: &PatternCtx<'_>) -> Result<Vec<Pass>, PlanError> {
        Ok(self
            .rows
            .iter()
            .enumerate()
            .map(|(i, &y)| Pass::Guide {
                info: PassInfo::cut(i as u32, self.depth),
                path: Polyline3::new(
                    [-self.half_width, 0.0, self.half_width]
                        .map(|x| Point3::new(self.center_x + x, y, self.depth))
                        .to_vec(),
                )
                .unwrap(),
                projection: None,
            })
            .collect())
    }
}

fn resolve_feature(
    part: &TriMesh,
    pattern: &dyn Pattern,
    depth: f64,
    projection: Unit3,
) -> (ResolvedOperation, PlanWork) {
    let chart = sphere_chart();
    let region = sphere_region();
    let policy = LeadLean {
        lead: FEATURE_LEAD,
        lean: 0.0,
    };
    let slice = Slice {
        model: "xyzbc-head-head",
        chart: &chart,
        region: &region,
        policy: &policy,
        part,
        angle: 0.0,
        depth,
    };
    let run = |threads| {
        slice.with_job(threads, |job, env| {
            let job = OpInput {
                pattern,
                region: None,
                projection: Projection::Fixed(projection),
                ..job.clone()
            };
            // These fixtures exercise the physical ball-offset normal and
            // its fixed-point solve, including on the stationary witnesses.
            let options = PlanOptions {
                contact_normal_crease_rad: None,
                ..PlanOptions::default()
            };
            pipeline::resolve_with_stats(&job, env, &options).unwrap()
        })
    };
    let (one, stats) = run(1);
    let (many, parallel_stats) = run(4);
    assert_eq!(one, many);
    assert_eq!(stats.work, parallel_stats.work);
    assert!(stats.work.contact_policy_iterations > 0);
    assert!((1..=24).contains(&stats.work.max_contact_policy_iterations));
    (one, stats.work)
}

fn resolve_guides(
    part: &TriMesh,
    guides: Guides,
    projection: Unit3,
) -> (ResolvedOperation, PlanWork) {
    let (result, work) = resolve_feature(part, &guides, guides.depth, projection);
    assert_eq!(work.policy_splits, 0);
    assert_eq!(result.passes.len(), guides.rows.len());
    let tolerance = BUDGET.share(ToleranceStage::Orientation) / assembly().reach();
    for pass in &result.passes {
        assert_eq!(pass.split_before, None);
        assert_eq!(pass.split_after, None);
        for sample in &pass.samples {
            let n = ball_normal(sample).get();
            let tangent = (Vec3::X - n * n.x).normalize();
            let (sin, cos) = FEATURE_LEAD.sin_cos();
            let expected = Unit3::new(n * cos + tangent * sin).unwrap();
            assert!(
                sample.axis.angle_to(&expected) <= tolerance,
                "LeadLean disagrees with the ball normal at {}",
                sample.tip,
            );
        }
    }
    (result, work)
}

const HALF_DIHEDRAL: f64 = 5.0_f64.to_radians();

fn roof() -> TriMesh {
    let vertices = [-1.0_f64, 0.0, 1.0]
        .into_iter()
        .flat_map(|x| [-0.9, 0.9].map(move |y| Point3::new(x, y, -x.abs() * HALF_DIHEDRAL.tan())))
        .collect();
    mesh(vertices, vec![[0, 2, 3], [0, 3, 1], [2, 4, 5], [2, 5, 3]])
}

fn coarse_sphere() -> TriMesh {
    let part = coupons::icosphere(COARSE_SPHERE_RADIUS, 1);
    let rotation = DQuat::from_rotation_z(0.31)
        * DQuat::from_rotation_arc(part.vertices()[0].normalize(), Vec3::Z);
    part.transformed(&Rigid::<Part, Part>::from_rotation_translation(rotation, Vec3::ZERO).unwrap())
        .unwrap()
}

#[test]
fn ball_lead_lean_turns_continuously_across_ten_degree_mesh_edge() {
    let (result, _) = resolve_guides(
        &roof(),
        Guides {
            center_x: -BALL_RADIUS * FEATURE_LEAD.sin(),
            half_width: 0.15,
            depth: -0.25,
            rows: vec![-0.19, 0.13],
        },
        Unit3::Z,
    );
    let tolerance = BUDGET.share(ToleranceStage::Orientation) / assembly().reach();
    for pass in &result.passes {
        let first = pass.samples.first().unwrap();
        let last = pass.samples.last().unwrap();
        assert!(first.contact.unwrap().point.x < -0.05);
        assert!(last.contact.unwrap().point.x > 0.05);
        assert!((first.axis.angle_to(&last.axis) - 2.0 * HALF_DIHEDRAL).abs() < 0.01);

        // Planar flanks have zero offset curvature, and the ball-centre locus
        // around the shared edge has curvature 1/r. Pure lead rotates both
        // normals about the same direction and preserves their angular change.
        for pair in pass.samples.windows(2) {
            let distance = ball_center(&pair[0]).distance(ball_center(&pair[1]));
            let angle = pair[0].axis.angle_to(&pair[1].axis);
            let bound = 2.0 * (distance / (2.0 * BALL_RADIUS)).min(1.0).asin();
            assert!(
                angle <= bound + 2.0 * tolerance,
                "tool axis turns {angle} rad over {distance} mm across the edge, exceeding the ball-offset curvature bound {bound} rad",
            );
        }
        let on_edge: Vec<_> = pass
            .samples
            .iter()
            .filter(|sample| sample.contact.unwrap().point.x.abs() < 1.0e-9)
            .collect();
        assert!(
            on_edge.first().is_some_and(|first| on_edge
                .last()
                .is_some_and(|last| first.axis.angle_to(&last.axis) > 0.08)),
            "the axis must keep turning while the witness stays on the shared edge"
        );
    }
}

#[test]
fn oblique_ball_edge_projection_converges_with_damping() {
    // On the rounded offset at the ridge, an angle error in the spindle
    // changes the next normal angle by cos(lead - cast) / cos(cast).
    // This is below -1 at the ridge, so successive plain updates overshoot.
    let cast = -66.0_f64.to_radians();
    let (sin, cos) = cast.sin_cos();
    let direction = Unit3::new(Vec3::new(sin, 0.0, cos)).unwrap();
    let depth = -0.1;
    let tip = BALL_RADIUS * Vec3::new(-FEATURE_LEAD.sin(), 0.0, 1.0 - FEATURE_LEAD.cos());
    let center_x = tip.x - (tip.z - depth) * cast.tan();
    let (result, work) = resolve_guides(
        &roof(),
        Guides {
            center_x,
            half_width: 0.095,
            depth,
            rows: vec![0.13],
        },
        direction,
    );
    assert!(work.contact_policy_damping_steps > 0);
    let pass = &result.passes[0];
    let s = pass.guide_parameters.as_ref().unwrap();
    let middle = s.iter().position(|&s| (s - 0.095).abs() < 1.0e-8).unwrap();
    let sample = &pass.samples[middle];
    assert!((sample.axis.angle_to(&Unit3::Z) - FEATURE_LEAD).abs() < 0.01);
    assert!(sample.contact.unwrap().point.x.abs() < 1.0e-9);
}

#[test]
fn ball_lead_lean_turns_continuously_across_coarse_icosphere_vertex() {
    let apex = COARSE_SPHERE_RADIUS * Vec3::Z;
    let (result, _) = resolve_guides(
        &coarse_sphere(),
        Guides {
            center_x: -BALL_RADIUS * FEATURE_LEAD.sin(),
            half_width: 0.24,
            depth: COARSE_SPHERE_RADIUS - 0.3,
            rows: vec![0.0],
        },
        Unit3::Z,
    );
    let samples = &result.passes[0].samples;
    assert!(samples.first().unwrap().contact.unwrap().point.x < -0.04);
    assert!(samples.last().unwrap().contact.unwrap().point.x > 0.04);
    let mut at_apex = samples
        .iter()
        .filter(|sample| sample.contact.unwrap().point.distance(apex) < 1.0e-9);
    let first = at_apex.next().expect("the guide must contact the apex");
    let last = at_apex
        .next_back()
        .expect("the vertex must support multiple axes");
    assert!(first.axis.angle_to(&last.axis) > 0.12);
}

#[test]
fn lead_lean_splits_a_sharp_guide_turn_at_the_sphere_apex() {
    const DEPTH: f64 = COARSE_SPHERE_RADIUS - 0.3;
    const LEG: f64 = 0.24;
    struct ApexCorner;
    impl Pattern for ApexCorner {
        fn generate(&self, _: &PatternCtx<'_>) -> Result<Vec<Pass>, PlanError> {
            Ok(vec![Pass::Guide {
                info: PassInfo::cut(0, DEPTH),
                path: Polyline3::new(vec![
                    Point3::new(-LEG, 0.0, DEPTH),
                    Point3::new(0.0, 0.0, DEPTH),
                    Point3::new(0.0, LEG, DEPTH),
                ])
                .unwrap(),
                projection: None,
            }])
        }
    }

    let (result, _) = resolve_feature(&coarse_sphere(), &ApexCorner, DEPTH, Unit3::Z);
    let [incoming, outgoing]: &[ResolvedPass; 2] = result.passes.as_slice().try_into().unwrap();
    assert_eq!(incoming.split_after, Some(SplitReason::AxisCorner));
    assert_eq!(outgoing.split_before, Some(SplitReason::AxisCorner));
    let incoming_s = incoming.guide_parameters.as_ref().unwrap().last().unwrap();
    let outgoing_s = outgoing.guide_parameters.as_ref().unwrap()[0];
    assert!((incoming_s - LEG).abs() < 1.0e-12);
    assert!((outgoing_s - LEG).abs() < 1.0e-12);
    let before = incoming.samples.last().unwrap();
    let after = outgoing.samples.first().unwrap();
    assert!(before.axis.angle_to(&after.axis) > 0.5);
}
