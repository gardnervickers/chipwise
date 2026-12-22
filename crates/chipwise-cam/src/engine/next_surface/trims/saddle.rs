//! Two independently generated contact fields on the same pair of trimmed
//! bilinear STEP patches. The shared trim is exactly x = 0, z = 0.
use crate::{analyse_step, engine::environment::part_mesh};
use chipwise_camcore::{
    axis::{Admissible, Fixed},
    chart::PlaneChart,
    pattern::Pattern,
    pipeline::{CollisionResponse, MoveFeeds, OpInput, PlanEnv, Projection, resolve},
    select::{Selection, Target},
};
use chipwise_contact::ClearanceScene;
use chipwise_cutter::{Assembly, AssemblyGeometry, Cutter, CutterShape};
use chipwise_geom::{
    Aabb2, Bvh, FaceId, Point2, Point3, Rigid, Unit3, glam::DQuat, tolerance::ToleranceBudget,
};
use chipwise_ops_surface::{
    parallel::{CuttingDirection, ParallelFinish},
    scallop::Scallop,
};
use chipwise_toolpath::{OpId, ToolId};

#[test]
fn two_patterns_cross_only_a_selected_saddle_mate() {
    let part = analyse_step(include_bytes!(
        "../../../../../../cam/fixtures/coupons/saddle.step"
    ))
    .unwrap();
    let mesh = part_mesh(&part).unwrap();
    let domain = super::build(&part, &mesh, mesh.triangles().len(), || false).unwrap();
    let bvh = Bvh::new(&mesh);
    let mut scene = ClearanceScene::new();
    scene.add_part("saddle", &mesh, 0., 0.).unwrap();
    let cutter = Assembly::new(
        Cutter::new(CutterShape::Ball { diameter: 1. }, 4.).unwrap(),
        AssemblyGeometry {
            stickout: 7.,
            shank_diameter: 1.,
            neck: None,
            gauge_length: None,
            spindle_nose: None,
        },
        None,
    )
    .unwrap();
    let admissible = Admissible::Single(Unit3::Z);
    let env = PlanEnv {
        pose_obstacles: None,
        part: &mesh,
        part_bvh: &bvh,
        scene: &scene,
        assembly: &cutter,
        admissible: &admissible,
        tolerance: ToleranceBudget::finishing(),
        stock: None,
        cancellation: Default::default(),
        progress: None,
    };
    let chart =
        PlaneChart::new(Rigid::from_rotation_translation(DQuat::IDENTITY, Point3::ZERO).unwrap())
            .with_domain(Aabb2 {
                min: Point2::splat(-5.),
                max: Point2::splat(5.),
            })
            .unwrap();
    let axis = Fixed(Unit3::Z);
    let parallel = ParallelFinish {
        angle: 0.07,
        stepover: 1.4,
        direction: CuttingDirection::Zigzag,
    };
    let scallop = Scallop::new(&mesh, 0.04).with_cusp_metric(&axis, None);
    for pattern in [&parallel as &dyn Pattern, &scallop] {
        let op = OpInput {
            op: OpId("saddle".into()),
            tool: ToolId("ball".into()),
            chart: &chart,
            region: None,
            pattern,
            policy: &axis,
            projection: Projection::ToolAxis,
            fit_located_arcs: false,
            collision_response: CollisionResponse::Fail,
            allowance: 0.,
            depth: -1.5,
            feeds: MoveFeeds {
                cut: 120.,
                lead: 110.,
                plunge: 60.,
                ramp: 110.,
                link: 180.,
                retract: 200.,
                rapid: None,
            },
            clearance_margin: 2.,
            parameters: Default::default(),
        };
        for both in [true, false] {
            let selection = Selection {
                target: Target::Faces(if both {
                    vec![FaceId(1), FaceId(0)]
                } else {
                    vec![FaceId(0)]
                }),
                ..Default::default()
            };
            let resolved = resolve(
                &op.with_selection(&selection)
                    .with_contact_domain(&domain)
                    .as_input(),
                &env,
            )
            .unwrap();
            let mut crossings = 0;
            for pass in &resolved.passes {
                let mut lo = f64::INFINITY;
                let mut hi = f64::NEG_INFINITY;
                for pose in &pass.samples {
                    let p = pose.contact.unwrap().point;
                    if !both {
                        assert!(p.x <= 1e-9, "{p:?}")
                    }
                    lo = lo.min(p.x);
                    hi = hi.max(p.x);
                }
                crossings += usize::from(lo < -0.01 && hi > 0.01);
            }
            assert_eq!(crossings > 0, both, "{:?}", resolved.trimmed);
        }
    }
}
